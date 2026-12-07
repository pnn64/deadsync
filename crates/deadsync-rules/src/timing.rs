use crate::judgment::{self, JudgeGrade, Judgment, TimingWindow};
use crate::note::Note;
use deadsync_core::input::MAX_COLS;
use deadsync_core::note::NoteType;
use deadsync_core::song_time::normalized_song_rate;
use deadsync_core::timing::{ROWS_PER_BEAT, beat_to_note_row, note_row_to_beat};
use deadlib_log::debug;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::Arc;


// --- ITGMania Parity Constants and Helpers ---
type TimingNs = i64;
const INVALID_TIMING_NS: TimingNs = i64::MIN;

#[inline(always)]
fn timing_ns_from_seconds(seconds: f32) -> TimingNs {
    let nanos = f64::from(seconds) * 1_000_000_000.0;
    nanos.clamp((i64::MIN + 1) as f64, i64::MAX as f64) as TimingNs
}

#[inline(always)]
fn timing_ns_to_seconds(time_ns: TimingNs) -> f32 {
    (time_ns as f64 * 1.0e-9) as f32
}

#[inline(always)]
fn timing_ns_delta_seconds(lhs: TimingNs, rhs: TimingNs) -> f32 {
    ((i128::from(lhs) - i128::from(rhs)) as f64 * 1.0e-9) as f32
}

#[inline(always)]
fn timing_ns_add_seconds(time_ns: TimingNs, delta_seconds: f32) -> TimingNs {
    time_ns.saturating_add(timing_ns_from_seconds(delta_seconds))
}

// ------------------ Unified Timing Windows (Gameplay + Visuals) ------------------
// All base windows are in seconds.
pub const TIMING_WINDOW_ADD_S: f32 = 0.0015; // +1.5ms padding applied by ITG/SM

// ITG tap windows (seconds, exclusive of TIMING_WINDOW_ADD_S).
pub const BASE_W1_S: f32 = 0.0215;
pub const BASE_W2_S: f32 = 0.0430;
pub const BASE_W3_S: f32 = 0.1020;
pub const BASE_W4_S: f32 = 0.1350;
pub const BASE_W5_S: f32 = 0.1800;
// Simply Love sets TimingWindowSecondsMine=0.070 across Casual/ITG/FA+.
pub const BASE_MINE_S: f32 = 0.0700;

// FA+ inner Fantastic window (W0) is defined using Simply Love's FA+ W1 timing.
// See SL.Preferences["FA+"].TimingWindowSecondsW1 in SL_Init.lua.
pub const BASE_FA_PLUS_W0_S: f32 = 0.0135;
pub const FA_PLUS_W0_MS: f32 = (BASE_FA_PLUS_W0_S + TIMING_WINDOW_ADD_S) * 1000.0;

// Arrow Cloud: 10ms FA+ support for "SmallerWhite".
// See Arrow Cloud's IsW010Judgment() helper (base 8.5ms + 1.5ms add == 10ms).
pub const BASE_FA_PLUS_W010_S: f32 = 0.0085;
pub const FA_PLUS_W010_MS: f32 = (BASE_FA_PLUS_W010_S + TIMING_WINDOW_ADD_S) * 1000.0;

#[derive(Copy, Clone, Debug)]
pub struct TimingProfile {
    // Unified ITG tap windows (seconds, already including TIMING_WINDOW_ADD_S), W1..W5.
    pub windows_s: [f32; 5],
    // Optional FA+ inner Fantastic window (seconds, already including TIMING_WINDOW_ADD_S).
    pub fa_plus_window_s: Option<f32>,
    // Mine window (seconds, already including TIMING_WINDOW_ADD_S).
    pub mine_window_s: f32,
}

impl TimingProfile {
    #[inline(always)]
    #[must_use]
    pub fn default_itg_with_fa_plus() -> Self {
        let windows_s = [
            BASE_W1_S + TIMING_WINDOW_ADD_S,
            BASE_W2_S + TIMING_WINDOW_ADD_S,
            BASE_W3_S + TIMING_WINDOW_ADD_S,
            BASE_W4_S + TIMING_WINDOW_ADD_S,
            BASE_W5_S + TIMING_WINDOW_ADD_S,
        ];
        let fa_plus_window_s = Some(BASE_FA_PLUS_W0_S + TIMING_WINDOW_ADD_S);
        let mine_window_s = mine_window_s();
        Self {
            windows_s,
            fa_plus_window_s,
            mine_window_s,
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn windows_ms(&self) -> [f32; 5] {
        let s = self.windows_s;
        [
            s[0] * 1000.0,
            s[1] * 1000.0,
            s[2] * 1000.0,
            s[3] * 1000.0,
            s[4] * 1000.0,
        ]
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct TimingProfileNs {
    pub windows_ns: [i64; 5],
    pub fa_plus_window_ns: Option<i64>,
    pub mine_window_ns: i64,
}

impl TimingProfileNs {
    #[inline(always)]
    #[must_use]
    pub fn from_profile_scaled(profile: &TimingProfile, seconds_per_second: f32) -> Self {
        #[inline(always)]
        fn scale_window_ns(seconds: f32, seconds_per_second: f32) -> TimingNs {
            let seconds_per_second = if seconds_per_second.is_finite() && seconds_per_second > 0.0 {
                seconds_per_second
            } else {
                1.0
            };
            let nanos = f64::from(seconds) * f64::from(seconds_per_second) * 1_000_000_000.0;
            nanos.round().clamp((i64::MIN + 1) as f64, i64::MAX as f64) as TimingNs
        }

        Self {
            windows_ns: profile
                .windows_s
                .map(|seconds| scale_window_ns(seconds, seconds_per_second)),
            fa_plus_window_ns: profile
                .fa_plus_window_s
                .map(|seconds| scale_window_ns(seconds, seconds_per_second)),
            mine_window_ns: scale_window_ns(profile.mine_window_s, seconds_per_second),
        }
    }
}

#[inline(always)]
#[must_use]
pub fn effective_windows_ms() -> [f32; 5] {
    TimingProfile::default_itg_with_fa_plus().windows_ms()
}

#[inline(always)]
#[must_use]
pub fn mine_window_s() -> f32 {
    BASE_MINE_S + TIMING_WINDOW_ADD_S
}

#[inline(always)]
#[must_use]
pub fn classify_offset_ns_with_disabled_windows(
    offset_ns: i64,
    profile: &TimingProfileNs,
    disabled_windows: &[bool; 5],
) -> Option<(JudgeGrade, TimingWindow)> {
    let abs = offset_ns.unsigned_abs();
    if !disabled_windows[0]
        && let Some(w0) = profile.fa_plus_window_ns
        && w0 >= 0
        && abs <= w0 as u64
    {
        return Some((JudgeGrade::Fantastic, TimingWindow::W0));
    }

    const RESULTS: [(JudgeGrade, TimingWindow); 5] = [
        (JudgeGrade::Fantastic, TimingWindow::W1),
        (JudgeGrade::Excellent, TimingWindow::W2),
        (JudgeGrade::Great, TimingWindow::W3),
        (JudgeGrade::Decent, TimingWindow::W4),
        (JudgeGrade::WayOff, TimingWindow::W5),
    ];
    for (index, &window_ns) in profile.windows_ns.iter().enumerate() {
        if !disabled_windows[index] && window_ns >= 0 && abs <= window_ns as u64 {
            return Some(RESULTS[index]);
        }
    }
    None
}

#[inline(always)]
#[must_use]
pub fn largest_enabled_tap_window_ns(
    profile: &TimingProfileNs,
    disabled_windows: &[bool; 5],
) -> Option<i64> {
    let windows = profile.windows_ns;
    let ordered = [
        (disabled_windows[4], windows[4]),
        (disabled_windows[3], windows[3]),
        (disabled_windows[2], windows[2]),
        (disabled_windows[1], windows[1]),
        (disabled_windows[0], windows[0]),
    ];
    for (disabled, window_ns) in ordered {
        if !disabled {
            return Some(window_ns);
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedUnit {
    Beats,
    Seconds,
}

#[derive(Debug, Clone, Copy)]
pub struct StopSegment {
    pub beat: f32,
    pub duration: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct DelaySegment {
    pub beat: f32,
    pub duration: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct WarpSegment {
    pub beat: f32,
    pub length: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct SpeedSegment {
    pub beat: f32,
    pub ratio: f32,
    pub delay: f32,
    pub unit: SpeedUnit,
}

#[derive(Debug, Clone, Copy)]
pub struct ScrollSegment {
    pub beat: f32,
    pub ratio: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct TimeSignatureSegment {
    pub beat: f32,
    pub numerator: i32,
    pub denominator: i32,
}

impl TimeSignatureSegment {
    /// ITGmania TimeSignatureSegment::GetNoteRowsPerMeasure.
    #[must_use]
    pub fn note_rows_per_measure(&self) -> i64 {
        (i64::from(ROWS_PER_BEAT) * 4 * i64::from(self.numerator)
            / i64::from(self.denominator.max(1)))
        .max(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickcountSegment {
    pub beat: f32,
    pub ticks: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComboSegment {
    pub beat: f32,
    pub combo: u32,
    pub miss_combo: u32,
}

#[derive(Debug, Clone)]
pub struct TimingSegments {
    pub beat0_offset_adjust: f32,
    pub bpms: Vec<(f32, f32)>,
    pub stops: Vec<StopSegment>,
    pub delays: Vec<DelaySegment>,
    pub warps: Vec<WarpSegment>,
    pub speeds: Vec<SpeedSegment>,
    pub scrolls: Vec<ScrollSegment>,
    pub fakes: Vec<FakeSegment>,
    pub time_signatures: Vec<TimeSignatureSegment>,
    pub tickcounts: Vec<TickcountSegment>,
    pub combos: Vec<ComboSegment>,
}

impl Default for TimingSegments {
    fn default() -> Self {
        Self {
            beat0_offset_adjust: 0.0,
            bpms: Vec::new(),
            stops: Vec::new(),
            delays: Vec::new(),
            warps: Vec::new(),
            speeds: Vec::new(),
            scrolls: Vec::new(),
            fakes: Vec::new(),
            time_signatures: default_time_signatures(),
            tickcounts: default_tickcounts(),
            combos: default_combos(),
        }
    }
}

#[must_use]
pub const fn default_time_signature() -> TimeSignatureSegment {
    TimeSignatureSegment {
        beat: 0.0,
        numerator: 4,
        denominator: 4,
    }
}

#[must_use]
pub fn default_time_signatures() -> Vec<TimeSignatureSegment> {
    vec![default_time_signature()]
}

#[must_use]
pub fn default_tickcounts() -> Vec<TickcountSegment> {
    vec![TickcountSegment {
        beat: 0.0,
        ticks: 4,
    }]
}

#[must_use]
pub const fn default_combo() -> ComboSegment {
    ComboSegment {
        beat: 0.0,
        combo: 1,
        miss_combo: 1,
    }
}

#[must_use]
pub fn default_combos() -> Vec<ComboSegment> {
    vec![default_combo()]
}

pub fn combo_multipliers_at_beat(segments: &[ComboSegment], beat: f32) -> (u32, u32) {
    let row = beat_to_note_row(beat);
    let index = segments.partition_point(|segment| beat_to_note_row(segment.beat) <= row);
    let segment = index
        .checked_sub(1)
        .and_then(|index| segments.get(index))
        .copied()
        .unwrap_or_else(default_combo);
    (segment.combo, segment.miss_combo)
}

#[derive(Debug, Clone, Copy)]
struct SpeedRuntime {
    start_time_ns: TimingNs,
    end_time_ns: TimingNs,
    start_time: f32,
    end_time: f32,
    prev_ratio: f32,
}

#[derive(Debug, Clone, Copy)]
struct ScrollPrefix {
    beat: f32,
    cum_displayed: f32,
    ratio: f32,
}

#[derive(Debug, Clone)]
pub struct TimingData {
    /// A pre-calculated mapping from a note row index to its precise beat.
    row_to_beat: Arc<[f32]>,
    /// Immutable BPM events shared across offset changes.
    bpms: Arc<[BpmPoint]>,
    // Song-lifetime, exact-size tables built at chart load. They are immutable
    // during play, shared by TimingData clones, and freed with the last clone.
    // Reads never allocate, miss, evict, prune, or require synchronization.
    stops: Arc<[StopSegment]>,
    delays: Arc<[DelaySegment]>,
    warps: Arc<[WarpSegment]>,
    speeds: Arc<[SpeedSegment]>,
    scrolls: Arc<[ScrollSegment]>,
    fakes: Arc<[FakeSegment]>,
    time_signatures: Arc<[TimeSignatureSegment]>,
    speed_runtime: Arc<[SpeedRuntime]>,
    scroll_prefix: Arc<[ScrollPrefix]>,
    pause_rows_sorted: [bool; 2],
    scroll_prefix_sorted: bool,
    bpms_strictly_sorted: bool,
    monotonic_row_times: bool,
    // Calibration is stored in real seconds for native helpers with explicit rates.
    global_offset_sec: f32,
    global_offset_rate: f32,
    // Integer timing uses the calibration already scaled into music nanoseconds.
    global_offset_ns: TimingNs,
    beat0_offset_ns: TimingNs,
    native_song_offset_sec: f32,
    native_group_offset_sec: f32,
    max_bpm: f32,
}

impl Default for TimingData {
    fn default() -> Self {
        Self {
            row_to_beat: Arc::default(),
            bpms: Arc::default(),
            stops: Arc::default(),
            delays: Arc::default(),
            warps: Arc::default(),
            speeds: Arc::default(),
            scrolls: Arc::default(),
            fakes: Arc::default(),
            time_signatures: Arc::default(),
            speed_runtime: Arc::default(),
            scroll_prefix: Arc::default(),
            pause_rows_sorted: [false; 2],
            scroll_prefix_sorted: false,
            bpms_strictly_sorted: false,
            monotonic_row_times: true,
            global_offset_sec: 0.0,
            global_offset_rate: 1.0,
            global_offset_ns: 0,
            beat0_offset_ns: 0,
            native_song_offset_sec: 0.0,
            native_group_offset_sec: 0.0,
            max_bpm: 0.0,
        }
    }
}

#[derive(Debug, Clone, Default, Copy)]
struct BpmPoint {
    beat: f32,
    bpm: f32,
}

#[derive(Debug, Clone, Copy)]
struct GetBeatStarts {
    bpm_idx: usize,
    stop_idx: usize,
    delay_idx: usize,
    warp_idx: usize,
    last_row: i32,
    last_time_ns: TimingNs,
    warp_destination: f32,
    is_warping: bool,
}

impl Default for GetBeatStarts {
    fn default() -> Self {
        Self {
            bpm_idx: 0,
            stop_idx: 0,
            delay_idx: 0,
            warp_idx: 0,
            last_row: 0,
            last_time_ns: 0,
            warp_destination: 0.0,
            is_warping: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BeatInfoCache {
    start: GetBeatStarts,
    last_elapsed_time_ns: TimingNs,
    global_offset_ns: TimingNs,
}

/// Song-lifetime, game-thread cursor for native float timing. Fixed-size and
/// allocation-free; advances only through crossed events. Rewinds or offset
/// edits restart traversal. No eviction, background work, or runtime counters;
/// the owner drops it with the song. A reset can traverse the whole timing map.
#[derive(Debug, Clone)]
pub struct SongPositionCache {
    start: GetBeatStarts,
    time: f32,
    last_seconds: f32,
    beat_start_ns: TimingNs,
    global_offset_ns: TimingNs,
}

/// A checked interval of the native float clock between timing events.
#[derive(Clone, Copy, Debug)]
pub struct NativeSongPositionSpan {
    from_seconds: f32,
    end_elapsed: f32,
    offset: f32,
    start_time: f32,
    start_beat: f32,
    bps: f32,
}

impl NativeSongPositionSpan {
    #[inline]
    #[must_use]
    pub fn crossed_row_at(&self, seconds: f32) -> Option<i32> {
        let elapsed = seconds + self.offset;
        if seconds >= self.from_seconds && elapsed < self.end_elapsed {
            let beat = self.start_beat + (elapsed - self.start_time) * self.bps;
            Some((beat * ROWS_PER_BEAT as f32) as i32)
        } else {
            None
        }
    }

    /// The latest verified time before `next_row` can be crossed in this span.
    #[must_use]
    pub fn crossed_row_quiet_until(&self, seconds: f32, next_row: i32) -> Option<f32> {
        let first_row = next_row.max(0);
        // CrossedRows truncates toward zero, so row zero can be reached from
        // a negative beat as soon as the scaled position is greater than -1.
        let cutoff_beat =
            (if first_row == 0 { -1 } else { first_row }) as f32 / ROWS_PER_BEAT as f32;
        self.quiet_until(seconds, cutoff_beat, |beat| {
            ((beat * ROWS_PER_BEAT as f32) as i32) < first_row
        })
    }

    fn quiet_until(
        &self,
        seconds: f32,
        cutoff_beat: f32,
        is_quiet: impl Fn(f32) -> bool,
    ) -> Option<f32> {
        if seconds < self.from_seconds {
            return None;
        }
        let estimate = (self.start_time + (cutoff_beat - self.start_beat) / self.bps) - self.offset;
        let probe = estimate.min(self.end_elapsed - self.offset).next_down();
        // Verify the inverse with the native forward arithmetic. With a
        // positive slope and no intervening event, the row can only advance.
        let safe = |time: f32| {
            let elapsed = time + self.offset;
            time > seconds
                && elapsed.is_finite()
                && elapsed < self.end_elapsed
                && is_quiet(self.start_beat + (elapsed - self.start_time) * self.bps)
        };
        if safe(probe) {
            Some(probe)
        } else {
            let midpoint = seconds.midpoint(probe);
            safe(midpoint).then_some(midpoint)
        }
    }
}

impl SongPositionCache {
    #[must_use]
    pub fn new(timing: &TimingData) -> Self {
        let beat_start_ns = timing.beat_start_time_ns();
        Self {
            start: GetBeatStarts::default(),
            // TimingData::GetBeatAndBPSFromElapsedTimeNoOffset subtracts the
            // original float offsets separately. Reconstructing their sum
            // from integer nanoseconds changes the initial native beat.
            time: -timing.native_song_offset_sec - timing.native_group_offset_sec,
            last_seconds: f32::NAN,
            beat_start_ns,
            global_offset_ns: timing.global_offset_ns,
        }
    }

    pub fn reset(&mut self, timing: &TimingData) {
        *self = Self::new(timing);
    }
}

impl BeatInfoCache {
    #[must_use]
    pub fn new(timing: &TimingData) -> Self {
        let mut cache = Self {
            start: GetBeatStarts::default(),
            last_elapsed_time_ns: INVALID_TIMING_NS,
            global_offset_ns: timing.global_offset_ns,
        };
        cache.start.last_time_ns = timing.beat_start_time_ns();
        cache
    }

    pub fn reset(&mut self, timing: &TimingData) {
        self.start = GetBeatStarts::default();
        self.start.last_time_ns = timing.beat_start_time_ns();
        self.last_elapsed_time_ns = INVALID_TIMING_NS;
        self.global_offset_ns = timing.global_offset_ns;
    }
}

/// Game-thread cursor for a nondecreasing batch of beat-to-time queries.
///
/// The caller owns it for one load or rebuild pass. It contains no heap storage,
/// performs no synchronization, and resets to the timing origin on a rewind or
/// offset change. There is no capacity, miss, eviction, or destruction work.
#[derive(Debug, Clone)]
pub struct BeatTimeCache {
    start: GetBeatStarts,
    last_row: i32,
    beat_start_time_ns: TimingNs,
    global_offset_ns: TimingNs,
}

impl BeatTimeCache {
    #[must_use]
    pub fn new(timing: &TimingData) -> Self {
        let beat_start_time_ns = timing.beat_start_time_ns();
        let start = GetBeatStarts {
            last_time_ns: beat_start_time_ns,
            ..GetBeatStarts::default()
        };
        Self {
            start,
            last_row: i32::MIN,
            beat_start_time_ns,
            global_offset_ns: timing.global_offset_ns,
        }
    }

    pub fn reset(&mut self, timing: &TimingData) {
        self.start = GetBeatStarts::default();
        self.beat_start_time_ns = timing.beat_start_time_ns();
        self.start.last_time_ns = self.beat_start_time_ns;
        self.last_row = i32::MIN;
        self.global_offset_ns = timing.global_offset_ns;
    }
}

/// Game-thread cursor for nondecreasing displayed-beat queries.
///
/// The cursor borrows no storage and allocates nothing. Initial queries and
/// rewinds search validated scroll prefixes; ordinary chart-order queries
/// advance each prefix at most once during the batch.
#[derive(Debug, Clone, Copy, Default)]
pub struct DisplayedBeatCache {
    next_prefix: usize,
    last_beat: f32,
    initialized: bool,
}

impl DisplayedBeatCache {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            next_prefix: 0,
            last_beat: 0.0,
            initialized: false,
        }
    }

    pub const fn reset(&mut self) {
        self.next_prefix = 0;
        self.last_beat = 0.0;
        self.initialized = false;
    }
}

#[derive(Debug, Clone, Copy)]
struct GetBeatArgs {
    elapsed_time_ns: TimingNs,
    beat: f32,
    bpm_out: f32,
    warp_dest_out: f32,
    warp_begin_out: i32,
    freeze_out: bool,
    delay_out: bool,
}

impl Default for GetBeatArgs {
    fn default() -> Self {
        Self {
            elapsed_time_ns: INVALID_TIMING_NS,
            beat: 0.0,
            bpm_out: 0.0,
            warp_dest_out: 0.0,
            warp_begin_out: 0,
            freeze_out: false,
            delay_out: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BeatInfo {
    pub beat: f32,
    pub bpm: f32,
    pub is_in_freeze: bool,
    pub is_in_delay: bool,
}

#[derive(PartialEq, Eq)]
enum TimingEvent {
    Bpm,
    Stop,
    Delay,
    StopDelay,
    Warp,
    WarpDest,
    Marker,
    NotFound,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FakeSegment {
    pub beat: f32,
    pub length: f32,
}

fn sorted_timing_table<T: Clone>(values: &[T], beat: impl Fn(&T) -> f32) -> Arc<[T]> {
    if values.is_empty() {
        return Arc::default();
    }
    let mut output: Arc<[T]> = Arc::from(values);
    if !values
        .windows(2)
        .all(|pair| beat(&pair[0]) <= beat(&pair[1]))
    {
        Arc::make_mut(&mut output)
            .sort_by(|a, b| beat(a).partial_cmp(&beat(b)).unwrap_or(Ordering::Less));
    }
    output
}

fn bpm_points(bpms: &[(f32, f32)]) -> (Arc<[BpmPoint]>, f32) {
    let bpms = if bpms.is_empty() {
        &[(0.0, 60.0)]
    } else {
        bpms
    };
    let mut max_bpm = 0.0;
    let mut points: Arc<[BpmPoint]> = bpms
        .iter()
        .map(|&(beat, bpm)| {
            if bpm.is_finite() && bpm > max_bpm {
                max_bpm = bpm;
            }
            BpmPoint { beat, bpm }
        })
        .collect();
    if !bpms.windows(2).all(|pair| pair[0].0 <= pair[1].0) {
        Arc::get_mut(&mut points)
            .expect("new BPM table must be uniquely owned")
            .sort_by(|a, b| a.beat.partial_cmp(&b.beat).unwrap_or(Ordering::Less));
    }
    (points, max_bpm)
}

// Stop/delay tables are private and immutable. Validate row order at load,
// retaining the original scan for malformed tables and tiny inputs.
#[inline(always)]
fn pause_at_row<T>(
    segments: &[T],
    row: i32,
    sorted: bool,
    value: impl Fn(&T) -> (f32, f32),
) -> bool {
    let matches = |segment: &T| {
        let (beat, duration) = value(segment);
        beat_to_note_row(beat) == row && duration.is_finite() && duration != 0.0
    };
    if segments.len() <= 8 || !sorted {
        return segments.iter().any(matches);
    }
    if matches(&segments[0]) {
        return true;
    }
    let start = segments.partition_point(|segment| beat_to_note_row(value(segment).0) < row);
    segments[start..]
        .iter()
        .take_while(|segment| beat_to_note_row(value(segment).0) == row)
        .any(matches)
}

impl TimingData {
    #[must_use]
    pub fn from_segments(
        song_offset_sec: f32,
        global_offset_sec: f32,
        segments: &TimingSegments,
        row_to_beat: &[f32],
    ) -> Self {
        let stops = sorted_timing_table(&segments.stops, |segment| segment.beat);
        let delays = sorted_timing_table(&segments.delays, |segment| segment.beat);
        let warps = sorted_timing_table(&segments.warps, |segment| segment.beat);
        let speeds = sorted_timing_table(&segments.speeds, |segment| segment.beat);
        let scrolls = sorted_timing_table(&segments.scrolls, |segment| segment.beat);
        let fakes = sorted_timing_table(&segments.fakes, |segment| segment.beat);

        let song_offset_sec = song_offset_sec + segments.beat0_offset_adjust;
        let song_offset_ns = timing_ns_from_seconds(song_offset_sec);
        let global_offset_ns = timing_ns_from_seconds(global_offset_sec);

        let (bpms, max_bpm) = bpm_points(&segments.bpms);
        // Seed conversions at beat zero before timing events. A row-zero
        // delay advances the clock before the beat-zero note and any warp.
        let beat0_offset_ns = song_offset_ns.saturating_neg().saturating_sub(global_offset_ns);

        // sorted_timing_table orders non-NaN beats. Row rounding and the
        // saturating float-to-int cast are monotonic, including infinities.
        // NaNs can break that order, so those tables retain the scan.
        let pause_rows_sorted = [
            stops.len() > 8 && stops.iter().all(|segment| !segment.beat.is_nan()),
            delays.len() > 8 && delays.iter().all(|segment| !segment.beat.is_nan()),
        ];
        let scroll_prefix_sorted = scrolls.windows(2).all(|pair| pair[0].beat <= pair[1].beat);
        let bpms_strictly_sorted = bpms.windows(2).all(|pair| pair[0].beat < pair[1].beat);
        // Leave room for the signed row differences in the timing walk.
        let usable_row = |beat: f32| {
            beat.is_finite() && beat_to_note_row(beat).unsigned_abs() <= i32::MAX as u32 / 2
        };
        let positive_pause = |beat, duration: f32| {
            usable_row(beat) && duration.is_finite() && duration >= 0.0
        };
        let monotonic_row_times = warps.is_empty()
            && bpms.iter().all(|point| {
                usable_row(point.beat) && point.bpm.is_finite() && point.bpm / 60.0 > 0.0
            })
            && stops.iter().all(|stop| positive_pause(stop.beat, stop.duration))
            && delays.iter().all(|delay| positive_pause(delay.beat, delay.duration));
        let mut timing_with_stops = Self {
            row_to_beat: if row_to_beat.is_empty() {
                Arc::default()
            } else {
                Arc::from(row_to_beat)
            },
            bpms,
            stops,
            delays,
            warps,
            speeds,
            scrolls,
            fakes,
            time_signatures: sorted_timing_table(&segments.time_signatures, |segment| segment.beat),
            speed_runtime: Arc::default(),
            scroll_prefix: Arc::default(),
            pause_rows_sorted,
            scroll_prefix_sorted,
            bpms_strictly_sorted,
            monotonic_row_times,
            global_offset_sec,
            global_offset_rate: 1.0,
            global_offset_ns,
            beat0_offset_ns,
            native_song_offset_sec: -song_offset_sec,
            native_group_offset_sec: 0.0,
            max_bpm,
        };

        timing_with_stops.rebuild_speed_runtime();

        if !timing_with_stops.scrolls.is_empty() {
            let mut cum_displayed = 0.0_f32;
            let mut last_real_beat = 0.0_f32;
            let mut last_ratio = 1.0_f32;
            timing_with_stops.scroll_prefix = timing_with_stops
                .scrolls
                .iter()
                .map(|seg| {
                    // TimingData::GetDisplayedBeat rounds the product before adding.
                    cum_displayed += (seg.beat - last_real_beat) * last_ratio;
                    let prefix = ScrollPrefix {
                        beat: seg.beat,
                        cum_displayed,
                        ratio: seg.ratio,
                    };
                    last_real_beat = seg.beat;
                    last_ratio = seg.ratio;
                    prefix
                })
                .collect();
        }

        debug!("TimingData processed {} note rows.", row_to_beat.len());

        timing_with_stops
    }

    /// Native NoteRowToMeasureAndBeat rounds completed signature segments up
    /// and the current segment down, even when a signature starts mid-measure.
    #[must_use]
    pub fn measure_index_at_beat(&self, beat: f32) -> usize {
        let row = beat_to_note_row(beat);
        if self.time_signatures.is_empty() { return (row.max(0) / 192) as usize; }
        let mut measure = 0_i64;
        for (index, signature) in self.time_signatures.iter().enumerate() {
            let start = i64::from(beat_to_note_row(signature.beat));
            let end = self.time_signatures.get(index + 1)
                .map_or(i64::MAX, |next| i64::from(beat_to_note_row(next.beat)));
            let rows_per_measure = signature.note_rows_per_measure();
            if i64::from(row) < end {
                return (measure + (i64::from(row) - start) / rows_per_measure).max(0) as usize;
            }
            measure += (end - start + rows_per_measure - 1) / rows_per_measure;
        }
        measure.max(0) as usize
    }

    #[must_use]
    pub fn time_signature_segments(&self) -> &[TimeSignatureSegment] {
        &self.time_signatures
    }

    #[inline(always)]
    #[must_use]
    pub fn is_fake_at_beat(&self, beat: f32) -> bool {
        if self.fakes.is_empty() {
            return false;
        }
        let row = beat_to_note_row(beat);
        let beat_row = note_row_to_beat(row);
        // Mirror ITGmania row semantics by quantizing the query beat first.
        let idx = self
            .fakes
            .partition_point(|seg| beat_to_note_row(seg.beat) <= row);
        if idx == 0 {
            return false;
        }
        let seg = self.fakes[idx - 1];
        beat_row >= seg.beat && beat_row < seg.beat + seg.length
    }

    #[inline(always)]
    fn has_stop_or_delay_at_row(&self, row: i32) -> bool {
        if self.stops.len() <= 8 && self.delays.len() <= 8 {
            return self.stops.iter().any(|seg| {
                beat_to_note_row(seg.beat) == row && seg.duration.is_finite() && seg.duration != 0.0
            }) || self.delays.iter().any(|seg| {
                beat_to_note_row(seg.beat) == row && seg.duration.is_finite() && seg.duration != 0.0
            });
        }
        pause_at_row(&self.stops, row, self.pause_rows_sorted[0], |seg| {
            (seg.beat, seg.duration)
        }) || pause_at_row(&self.delays, row, self.pause_rows_sorted[1], |seg| {
            (seg.beat, seg.duration)
        })
    }

    #[inline(always)]
    #[must_use]
    pub fn is_warp_at_beat(&self, beat: f32) -> bool {
        if self.warps.is_empty() {
            return false;
        }
        let row = beat_to_note_row(beat);
        let beat_row = note_row_to_beat(row);
        let idx = self
            .warps
            .partition_point(|seg| beat_to_note_row(seg.beat) <= row);
        if idx == 0 {
            return false;
        }
        let seg = self.warps[idx - 1];
        // Ignore degenerate or negative-length warps
        if !(seg.length.is_finite() && seg.length > 0.0) {
            return false;
        }
        if !(seg.beat <= beat_row && beat_row < seg.beat + seg.length) {
            return false;
        }

        // ITGmania allows rows with an explicit stop/delay on the warp start row
        // to remain judgable, enabling stop+warp patterns like NULCTRL.
        if self.stops.is_empty() && self.delays.is_empty() {
            return true;
        }

        !self.has_stop_or_delay_at_row(row)
    }

    #[inline(always)]
    #[must_use]
    pub fn is_judgable_at_beat(&self, beat: f32) -> bool {
        !self.is_warp_at_beat(beat) && !self.is_fake_at_beat(beat)
    }

    #[inline(always)]
    #[must_use]
    pub fn get_beat_for_row(&self, row_index: usize) -> Option<f32> {
        self.row_to_beat.get(row_index).copied()
    }

    #[must_use]
    pub fn get_row_for_beat(&self, target_beat: f32) -> Option<usize> {
        let rows = self.row_to_beat.as_ref();
        if rows.is_empty() {
            return None;
        }

        let idx = match rows
            .binary_search_by(|beat| beat.partial_cmp(&target_beat).unwrap_or(Ordering::Less))
        {
            Ok(i) => i,
            Err(i) => {
                if i == 0 {
                    0
                } else if i >= rows.len() {
                    rows.len() - 1
                } else {
                    let lower = rows[i - 1];
                    let upper = rows[i];
                    if (target_beat - lower).abs() <= (upper - target_beat).abs() {
                        i - 1
                    } else {
                        i
                    }
                }
            }
        };

        Some(idx)
    }

    #[inline(always)]
    #[must_use]
    pub fn cutoff_row_for_note_row(&self, cutoff_note_row: i32) -> usize {
        // In this range f32 represents the halfway point exactly. At a tie,
        // an odd cutoff rounds down to the preceding (even) row.
        if !(-8_388_607..=8_388_608).contains(&cutoff_note_row) {
            return self
                .row_to_beat
                .partition_point(|&beat| beat_to_note_row(beat) < cutoff_note_row);
        }
        let halfway = cutoff_note_row as f32 - 0.5;
        let limit = if cutoff_note_row & 1 == 0 {
            halfway
        } else {
            halfway.next_up()
        };
        // NaN converts to row zero, so it sorts below a positive cutoff.
        self.row_to_beat.partition_point(|&beat| {
            (beat * ROWS_PER_BEAT as f32)
                .partial_cmp(&limit)
                .map_or(cutoff_note_row > 0, Ordering::is_lt)
        })
    }

    #[must_use]
    pub fn get_beat_info_from_time(&self, target_time_sec: f32) -> BeatInfo {
        self.get_beat_info_from_time_ns(timing_ns_from_seconds(target_time_sec))
    }

    #[must_use]
    pub fn get_beat_info_from_time_ns(&self, target_time_ns: i64) -> BeatInfo {
        let mut args = GetBeatArgs::default();
        args.elapsed_time_ns = target_time_ns.saturating_add(self.global_offset_ns);

        let mut start = GetBeatStarts::default();
        start.last_time_ns = self.beat_start_time_ns();

        self.get_beat_internal(&mut start, &mut args, u32::MAX as usize);

        BeatInfo {
            beat: args.beat,
            bpm: args.bpm_out,
            is_in_freeze: args.freeze_out,
            is_in_delay: args.delay_out,
        }
    }

    /// ITGmania's float song-position clock for compatibility-sensitive Lua.
    /// Each event rounds its accumulated seconds before the next event. Keep
    /// this separate from the integer clock used for note judgment.
    #[must_use]
    pub fn get_song_position(&self, seconds: f32) -> BeatInfo {
        self.get_song_position_with_rate(seconds, self.global_offset_rate)
    }

    /// Native beatnooffset effect clock. ITGmania's offset-independent lookup
    /// accumulates segment times from zero, then adds the song/group offset to
    /// the input timestamp. Applying that offset to each segment instead can
    /// change a beat by one float ULP and cross an effect's color-byte boundary.
    #[must_use]
    pub fn get_song_position_no_offset(&self, seconds: f32) -> BeatInfo {
        let mut cache = SongPositionCache::new(self);
        cache.time = 0.0;
        let seconds = seconds + (self.native_song_offset_sec + self.native_group_offset_sec);
        self.song_position_from_elapsed_time(seconds, &mut cache)
    }

    /// Native TimingData applies the current music rate to the global offset,
    /// even though the supplied timestamp is already in music seconds.
    #[must_use]
    pub fn get_song_position_with_rate(&self, seconds: f32, music_rate: f32) -> BeatInfo {
        self.get_song_position_cached_with_rate(seconds, music_rate, &mut SongPositionCache::new(self))
    }

    #[must_use]
    pub fn get_song_position_cached(
        &self,
        seconds: f32,
        cache: &mut SongPositionCache,
    ) -> BeatInfo {
        self.get_song_position_cached_with_rate(seconds, self.global_offset_rate, cache)
    }

    #[must_use]
    pub fn get_song_position_cached_with_rate(
        &self,
        seconds: f32,
        music_rate: f32,
        cache: &mut SongPositionCache,
    ) -> BeatInfo {
        let seconds = seconds + music_rate * self.global_offset_sec;
        if cache.global_offset_ns != self.global_offset_ns
            || cache.beat_start_ns != self.beat_start_time_ns()
            || cache.last_seconds.is_nan()
            || seconds < cache.last_seconds
        {
            cache.reset(self);
        }
        cache.last_seconds = seconds;
        self.song_position_from_elapsed_time(seconds, cache)
    }

    /// A cutoff query can skip through this time if `next_row` remains pending.
    /// The projection is confined to the native cursor's current linear span.
    #[must_use]
    pub fn note_cutoff_quiet_until(
        &self,
        seconds: f32,
        next_row: usize,
        cache: &SongPositionCache,
    ) -> Option<f32> {
        let beat = self.get_beat_for_row(next_row)?;
        if !beat.is_finite() {
            return None;
        }
        let cutoff_beat = (beat_to_note_row(beat) as f32 + 0.5) / ROWS_PER_BEAT as f32;
        self.native_song_position_span(seconds, cache)?
            .quiet_until(seconds, cutoff_beat, |beat| {
                self.cutoff_row_for_note_row(beat_to_note_row(beat)) <= next_row
            })
    }

    /// Project from a native position query at `seconds` to the next timing event.
    #[must_use]
    pub fn native_song_position_span(
        &self,
        seconds: f32,
        cache: &SongPositionCache,
    ) -> Option<NativeSongPositionSpan> {
        let offset = self.global_offset_rate * self.global_offset_sec;
        let now = seconds + offset;
        let start = cache.start;
        let bps = self.bpm_at_start(&start) / 60.0;
        if !now.is_finite()
            || now.to_bits() != cache.last_seconds.to_bits()
            || !cache.time.is_finite()
            || !bps.is_finite()
            || bps <= 0.0
            || start.is_warping
        {
            return None;
        }

        let mut row = i32::MAX;
        let mut event = TimingEvent::NotFound;
        find_event(
            &mut row,
            &mut event,
            start,
            0.0,
            false,
            &self.bpms,
            &self.warps,
            &self.stops,
            &self.delays,
        );
        let end = if event == TimingEvent::NotFound {
            f32::INFINITY
        } else {
            cache.time + note_row_to_beat(row.checked_sub(start.last_row)?) / bps
        };
        // A cursor inside a pause retains the prior linear span.
        if end.is_nan() || now >= end {
            return None;
        }

        Some(NativeSongPositionSpan {
            from_seconds: seconds,
            end_elapsed: end,
            offset,
            start_time: cache.time,
            start_beat: note_row_to_beat(start.last_row),
            bps,
        })
    }

    /// A skipped query can still be the previous timestamp for rewind detection.
    pub fn reset_song_position_cache_on_rewind(
        &self,
        seconds: f32,
        previous_seconds: f32,
        cache: &mut SongPositionCache,
    ) {
        let offset = self.global_offset_rate * self.global_offset_sec;
        if seconds + offset < previous_seconds + offset {
            cache.reset(self);
        }
    }

    fn song_position_from_elapsed_time(
        &self,
        seconds: f32,
        cache: &mut SongPositionCache,
    ) -> BeatInfo {
        let mut start = cache.start;
        let mut time = cache.time;
        let mut bpm = self.bpm_at_start(&start);
        let mut bps = bpm / 60.0;
        // Timing is an ordered event state machine; preserving native event
        // ordering and float operations matters more than splitting its cases.
        loop {
            let mut row = i32::MAX;
            let mut event = TimingEvent::NotFound;
            find_event(
                &mut row,
                &mut event,
                start,
                0.0,
                false,
                &self.bpms,
                &self.warps,
                &self.stops,
                &self.delays,
            );
            if event == TimingEvent::NotFound {
                break;
            }
            let duration = if start.is_warping {
                0.0
            } else {
                note_row_to_beat(row - start.last_row) / bps
            };
            let next_time = time + duration;
            if seconds < next_time {
                break;
            }
            time = next_time;
            match event {
                TimingEvent::WarpDest => start.is_warping = false,
                TimingEvent::Bpm => {
                    bpm = self.bpms[start.bpm_idx].bpm;
                    bps = bpm / 60.0;
                    start.bpm_idx += 1;
                }
                TimingEvent::Delay | TimingEvent::Stop | TimingEvent::StopDelay => {
                    if event != TimingEvent::Stop {
                        let delay = self.delays[start.delay_idx];
                        let end = time + delay.duration;
                        if seconds < end {
                            return BeatInfo {
                                beat: delay.beat,
                                bpm,
                                is_in_delay: true,
                                ..BeatInfo::default()
                            };
                        }
                        time = end;
                        start.delay_idx += 1;
                    }
                    if event != TimingEvent::Delay {
                        let stop = self.stops[start.stop_idx];
                        let end = time + stop.duration;
                        if seconds < end {
                            return BeatInfo {
                                beat: stop.beat,
                                bpm,
                                is_in_freeze: true,
                                ..BeatInfo::default()
                            };
                        }
                        time = end;
                        start.stop_idx += 1;
                    }
                }
                TimingEvent::Warp => {
                    start.is_warping = true;
                    let warp = self.warps[start.warp_idx];
                    start.warp_destination = start.warp_destination.max(warp.beat + warp.length);
                    start.warp_idx += 1;
                }
                _ => {}
            }
            start.last_row = row;
            // Keep the cursor before any incomplete pause. Resuming inside a
            // delay followed by a stop must retain the original event ordering.
            cache.start = start;
            cache.time = time;
        }
        BeatInfo {
            beat: note_row_to_beat(start.last_row) + (seconds - time) * bps,
            bpm,
            ..BeatInfo::default()
        }
    }

    pub fn get_beat_info_from_time_cached(
        &self,
        target_time_sec: f32,
        cache: &mut BeatInfoCache,
    ) -> BeatInfo {
        self.get_beat_info_from_time_ns_cached(timing_ns_from_seconds(target_time_sec), cache)
    }

    pub fn get_beat_info_from_time_ns_cached(
        &self,
        target_time_ns: i64,
        cache: &mut BeatInfoCache,
    ) -> BeatInfo {
        let elapsed_time_ns = target_time_ns.saturating_add(self.global_offset_ns);
        if cache.global_offset_ns != self.global_offset_ns
            || cache.last_elapsed_time_ns == INVALID_TIMING_NS
            || elapsed_time_ns < cache.last_elapsed_time_ns
        {
            cache.reset(self);
        }

        let mut args = GetBeatArgs::default();
        args.elapsed_time_ns = elapsed_time_ns;
        self.get_beat_internal(&mut cache.start, &mut args, u32::MAX as usize);
        cache.last_elapsed_time_ns = elapsed_time_ns;

        BeatInfo {
            beat: args.beat,
            bpm: args.bpm_out,
            is_in_freeze: args.freeze_out,
            is_in_delay: args.delay_out,
        }
    }

    #[must_use]
    pub fn get_beat_for_time(&self, target_time_sec: f32) -> f32 {
        self.get_beat_for_time_ns(timing_ns_from_seconds(target_time_sec))
    }

    #[must_use]
    pub fn get_beat_for_time_ns(&self, target_time_ns: i64) -> f32 {
        self.get_beat_info_from_time_ns(target_time_ns).beat
    }

    #[must_use]
    pub fn get_time_for_beat(&self, target_beat: f32) -> f32 {
        timing_ns_to_seconds(self.get_time_for_beat_ns(target_beat))
    }

    /// Converts continuous Lua/animation beats without snapping the marker to a
    /// note row. Timing segments retain their authored row semantics.
    #[must_use]
    pub fn get_time_for_beat_exact(&self, beat: f32) -> f32 {
        if !beat.is_finite() {
            return beat;
        }
        let mut start = GetBeatStarts::default();
        start.last_time_ns = self.beat_start_time_ns();
        let time = self.get_elapsed_time_internal_mut(&mut start, beat, usize::MAX, true);
        timing_ns_to_seconds(time.saturating_sub(self.global_offset_ns))
    }

    /// Convert a batch of continuous beats, retaining the event cursor for
    /// large BPM-only maps with unique, usable, row-aligned BPM changes.
    /// Other maps keep independent conversions. The iterator borrows the
    /// immutable timing data and holds only stack state; rewinds reset it.
    pub fn get_times_for_beats_exact<I>(&self, beats: I) -> impl Iterator<Item = f32>
    where
        I: Iterator<Item = f32>,
    {
        let cached = self.bpms.len() > 8
            && self.stops.is_empty()
            && self.delays.is_empty()
            && self.warps.is_empty()
            && self.supports_row_time_cache();
        let origin = GetBeatStarts {
            last_time_ns: self.beat_start_time_ns(),
            ..GetBeatStarts::default()
        };
        let mut start = origin;
        let mut last_beat = f32::NEG_INFINITY;
        beats.map(move |beat| {
            if !cached || !beat.is_finite() {
                return self.get_time_for_beat_exact(beat);
            }
            if beat < last_beat {
                start = origin;
            }
            last_beat = beat;
            let time = self.get_elapsed_time_internal_mut(&mut start, beat, usize::MAX, true);
            timing_ns_to_seconds(time.saturating_sub(self.global_offset_ns))
        })
    }

    /// Whether this beat map shares a continuous BPM-only clock. Offsets may
    /// differ: callers anchor that clock at this map's time for beat zero.
    #[must_use]
    pub fn matches_bpm_clock(&self, bpms: &[(f32, f32)]) -> bool {
        self.stops.is_empty()
            && self.delays.is_empty()
            && self.warps.is_empty()
            && self
                .bpms
                .iter()
                .map(|point| (point.beat, point.bpm))
                .eq(bpms.iter().copied())
    }

    #[must_use]
    pub fn get_time_for_beat_ns(&self, target_beat: f32) -> i64 {
        self.get_time_for_beat_internal_ns(target_beat)
            .saturating_sub(self.global_offset_ns)
    }

    /// Whether the prepared timing events guarantee nondecreasing song times
    /// for normal row-grid queries. Warps and unusual timing use direct probes.
    #[must_use]
    pub const fn row_times_are_monotonic(&self) -> bool {
        self.monotonic_row_times
    }

    /// Whether row-grid queries can resume the beat-time cursor without
    /// changing the result of independent conversions. The cursor recovers
    /// its BPM from the last event's quantized row; subrow or duplicate BPMs
    /// can resolve differently, so compatibility-sensitive callers fall back.
    #[must_use]
    pub fn supports_row_time_cache(&self) -> bool {
        let mut previous = None;
        for point in self.bpms.iter() {
            if !point.bpm.is_finite()
                || point.bpm <= 0.0
                || note_row_to_beat(beat_to_note_row(point.beat)) != point.beat
                || previous.is_some_and(|beat| beat >= point.beat)
            {
                return false;
            }
            previous = Some(point.beat);
        }
        true
    }

    /// Whether the native float cursor can resume with the same BPM and
    /// event order as a fresh lookup from the start of the song.
    #[must_use]
    pub fn supports_exact_song_position_cache(&self) -> bool {
        self.supports_row_time_cache()
            // The origin reads the BPM at beat zero before consuming events.
            // Before the first BPM event, a resumed cursor must recover that same BPM.
            && self.bpms.get(1).is_none_or(|point| point.beat > 0.0)
            && self.bpms.iter().all(|point| point.bpm / 60.0 > 0.0)
            && self.stops.iter().all(|stop| {
                stop.beat.is_finite() && stop.duration.is_finite() && stop.duration >= 0.0
            })
            && self.delays.iter().all(|delay| {
                delay.beat.is_finite() && delay.duration.is_finite() && delay.duration >= 0.0
            })
            && self.warps.iter().all(|warp| {
                warp.beat.is_finite()
                    && warp.length >= 0.0
                    && (warp.beat + warp.length).is_finite()
            })
            && (-self.native_song_offset_sec - self.native_group_offset_sec).is_finite()
            && (self.global_offset_rate * self.global_offset_sec).is_finite()
    }

    #[inline]
    pub fn get_time_for_beat_ns_cached(&self, target_beat: f32, cache: &mut BeatTimeCache) -> i64 {
        self.get_time_for_beat_internal_ns_cached(target_beat, cache)
            .saturating_sub(self.global_offset_ns)
    }

    /// Returns the internal (pre-global-offset) time for a beat. This lives in
    /// the same space as the audio stream's music position, so it is the value
    /// to use when scheduling assist ticks against the playback stream.
    #[must_use]
    pub fn get_time_for_beat_no_offset_ns(&self, target_beat: f32) -> i64 {
        self.get_time_for_beat_internal_ns(target_beat)
    }

    #[inline]
    pub fn get_time_for_beat_no_offset_ns_cached(
        &self,
        target_beat: f32,
        cache: &mut BeatTimeCache,
    ) -> i64 {
        self.get_time_for_beat_internal_ns_cached(target_beat, cache)
    }

    fn get_time_for_beat_internal_ns(&self, target_beat: f32) -> TimingNs {
        let mut starts = GetBeatStarts::default();
        starts.last_time_ns = self.beat_start_time_ns();
        self.get_elapsed_time_internal(&mut starts, target_beat)
    }

    fn get_time_for_beat_internal_ns_cached(
        &self,
        target_beat: f32,
        cache: &mut BeatTimeCache,
    ) -> TimingNs {
        if !target_beat.is_finite() || target_beat == f32::MAX {
            return self.get_time_for_beat_internal_ns(target_beat);
        }
        let target_row = beat_to_note_row(target_beat);
        let beat_start_time_ns = self.beat_start_time_ns();
        if cache.global_offset_ns != self.global_offset_ns
            || cache.beat_start_time_ns != beat_start_time_ns
            || target_row < cache.last_row
        {
            cache.reset(self);
        }
        let time_ns = self.get_elapsed_time_internal_mut(
            &mut cache.start,
            target_beat,
            u32::MAX as usize,
            false,
        );
        cache.last_row = target_row;
        time_ns
    }

    #[must_use]
    pub fn get_bpm_for_beat(&self, target_beat: f32) -> f32 {
        match self.bpms.as_ref() {
            [] => 60.0,
            [point] => point.bpm,
            points => {
                let index = match points.binary_search_by(|point| {
                    point
                        .beat
                        .partial_cmp(&target_beat)
                        .unwrap_or(Ordering::Less)
                }) {
                    Ok(i) => i,
                    Err(i) => i.saturating_sub(1),
                };
                points[index].bpm
            }
        }
    }

    // The event cursor already identifies the active BPM in ordinary playback.
    // Quantization can put a fractional event on the other side of last_row;
    // verify the interval, and retain binary search for duplicates/NaN tables.
    #[inline]
    fn bpm_at_start(&self, start: &GetBeatStarts) -> f32 {
        if self.bpms.len() <= 1 {
            return self.first_bpm();
        }
        let beat = note_row_to_beat(start.last_row);
        if self.bpms_strictly_sorted {
            let index = start.bpm_idx.saturating_sub(1);
            if let Some(point) = self.bpms.get(index)
                && point.beat <= beat
                && self.bpms.get(index + 1).is_none_or(|next| beat < next.beat)
            {
                return point.bpm;
            }
        }
        self.get_bpm_for_beat(beat)
    }

    #[inline(always)]
    #[must_use]
    pub fn first_bpm(&self) -> f32 {
        self.bpms.first().map_or(60.0, |p| p.bpm)
    }

    pub fn bpm_segments(&self) -> impl ExactSizeIterator<Item = (f32, f32)> + '_ {
        self.bpms.iter().map(|point| (point.beat, point.bpm))
    }

    #[inline(always)]
    #[must_use]
    pub fn has_bpm_changes(&self) -> bool {
        self.bpms.len() > 1
    }

    pub fn get_capped_max_bpm(&self, cap: Option<f32>) -> f32 {
        let mut max_bpm = self.max_bpm.max(0.0);

        if let Some(cap_value) = cap
            && cap_value > 0.0
        {
            max_bpm = max_bpm.min(cap_value);
        }

        if max_bpm > 0.0 { max_bpm } else { 60.0 }
    }
}

impl TimingData {
    fn beat_start_time_ns(&self) -> TimingNs {
        self.beat0_offset_ns
            .saturating_neg()
            .saturating_sub(self.global_offset_ns)
    }

    fn rebuild_speed_runtime(&mut self) {
        if self.speeds.is_empty() {
            // The immutable speed table already has an empty runtime.
            return;
        }

        let mut prev_ratio = 1.0_f32;
        let mut start_cache = BeatTimeCache::new(self);
        let mut end_cache = BeatTimeCache::new(self);
        self.speed_runtime = self
            .speeds
            .iter()
            .map(|seg| {
                // GetDisplayedSpeedPercent uses float endpoints before a delay.
                // Bake them separately from the integer gameplay timeline.
                let start_time = self.speed_start_time(seg.beat);
                let end_time = if seg.unit == SpeedUnit::Seconds {
                    start_time + seg.delay
                } else {
                    self.speed_start_time(seg.beat + seg.delay)
                };
                let start_time_ns = self.get_time_for_beat_ns_cached(seg.beat, &mut start_cache);
                let end_time_ns = if seg.delay <= 0.0 {
                    start_time_ns
                } else if seg.unit == SpeedUnit::Seconds {
                    timing_ns_add_seconds(start_time_ns, seg.delay)
                } else {
                    self.get_time_for_beat_ns_cached(seg.beat + seg.delay, &mut end_cache)
                };
                let value = SpeedRuntime {
                    start_time_ns,
                    end_time_ns,
                    start_time,
                    end_time,
                    prev_ratio,
                };
                prev_ratio = seg.ratio;
                value
            })
            .collect();
    }

    /// ITGmania's row-rounded float beat-to-song clock. Foreground activation
    /// initializes from the song/group offsets before float event accumulation,
    /// then applies the rate-scaled global offset. Integer judgment timing stays independent.
    #[must_use]
    pub fn get_song_time_for_beat(&self, beat: f32, music_rate: f32) -> f32 {
        let mut start = GetBeatStarts::default();
        let mut time = -self.native_song_offset_sec - self.native_group_offset_sec;
        let mut bps = self.get_bpm_for_beat(0.0) / 60.0;
        // Load-time native float traversal: rounding each event before adding
        // the next one differs from converting an accumulated integer time.
        loop {
            let mut row = i32::MAX;
            let mut event = TimingEvent::NotFound;
            find_event(
                &mut row,
                &mut event,
                start,
                beat,
                true,
                &self.bpms,
                &self.warps,
                &self.stops,
                &self.delays,
            );
            if event == TimingEvent::NotFound {
                break;
            }
            time += if start.is_warping {
                0.0
            } else {
                note_row_to_beat(row - start.last_row) / bps
            };
            match event {
                TimingEvent::Marker => break,
                TimingEvent::WarpDest => start.is_warping = false,
                TimingEvent::Bpm => {
                    bps = self.bpms[start.bpm_idx].bpm / 60.0;
                    start.bpm_idx += 1;
                }
                TimingEvent::Stop | TimingEvent::StopDelay => {
                    time += self.stops[start.stop_idx].duration;
                    start.stop_idx += 1;
                }
                TimingEvent::Delay => {
                    time += self.delays[start.delay_idx].duration;
                    start.delay_idx += 1;
                }
                TimingEvent::Warp => {
                    start.is_warping = true;
                    let warp = self.warps[start.warp_idx];
                    start.warp_destination = start.warp_destination.max(warp.beat + warp.length);
                    start.warp_idx += 1;
                }
                _ => {}
            }
            start.last_row = row;
        }
        time - music_rate * self.global_offset_sec
    }

    fn speed_start_time(&self, beat: f32) -> f32 {
        let row = beat_to_note_row(beat);
        let delay = self
            .delays
            .iter()
            .find(|seg| beat_to_note_row(seg.beat) == row)
            .map_or(0.0, |seg| seg.duration);
        let mut start = GetBeatStarts::default();
        let mut time = timing_ns_to_seconds(self.beat_start_time_ns());
        let mut bps = self.get_bpm_for_beat(0.0) / 60.0;
        // Load-time native float traversal: rounding each event before adding
        // the next one differs from converting an accumulated integer time.
        loop {
            let mut row = i32::MAX;
            let mut event = TimingEvent::NotFound;
            find_event(
                &mut row,
                &mut event,
                start,
                beat,
                true,
                &self.bpms,
                &self.warps,
                &self.stops,
                &self.delays,
            );
            if event == TimingEvent::NotFound {
                break;
            }
            time += if start.is_warping {
                0.0
            } else {
                note_row_to_beat(row - start.last_row) / bps
            };
            match event {
                TimingEvent::Marker => break,
                TimingEvent::WarpDest => start.is_warping = false,
                TimingEvent::Bpm => {
                    bps = self.bpms[start.bpm_idx].bpm / 60.0;
                    start.bpm_idx += 1;
                }
                TimingEvent::Stop | TimingEvent::StopDelay => {
                    time += self.stops[start.stop_idx].duration;
                    start.stop_idx += 1;
                }
                TimingEvent::Delay => {
                    time += self.delays[start.delay_idx].duration;
                    start.delay_idx += 1;
                }
                TimingEvent::Warp => {
                    start.is_warping = true;
                    let warp = self.warps[start.warp_idx];
                    start.warp_destination = start.warp_destination.max(warp.beat + warp.length);
                    start.warp_idx += 1;
                }
                _ => {}
            }
            start.last_row = row;
        }
        (time - self.global_offset_rate * self.global_offset_sec) - delay
    }

    /// Playback rate used to convert real-time calibration into music seconds.
    #[inline(always)]
    #[must_use]
    pub const fn global_offset_rate(&self) -> f32 {
        self.global_offset_rate
    }

    /// Update real-time calibration while retaining the configured playback rate.
    #[inline(always)]
    pub fn set_global_offset_seconds(&mut self, new_offset: f32) {
        self.set_global_offset_seconds_with_rate(new_offset, self.global_offset_rate);
    }

    /// Configure real-time calibration for integer judgment timing. Native
    /// float helpers that accept a rate retain the unscaled offset and apply
    /// their supplied rate once; ordinary conversions use this stored rate.
    #[inline(always)]
    pub fn set_global_offset_seconds_with_rate(&mut self, new_offset: f32, music_rate: f32) {
        let music_rate = normalized_song_rate(music_rate);
        let new_offset_ns = timing_ns_from_seconds(new_offset * music_rate);
        if self.global_offset_sec == new_offset && self.global_offset_rate == music_rate {
            return;
        }
        // Preserve the pre-calibration music origin. Only the offset applied
        // when converting between beats and calibrated song time changes.
        if !self.bpms.is_empty() {
            self.beat0_offset_ns = self
                .beat0_offset_ns
                .saturating_add(self.global_offset_ns.saturating_sub(new_offset_ns));
        }
        self.global_offset_sec = new_offset;
        self.global_offset_rate = music_rate;
        self.global_offset_ns = new_offset_ns;
        self.rebuild_speed_runtime();
        // scroll_prefix depends only on beats/ratios, not absolute time.
    }

    /// Shift song timing by adjusting beat0 offset in seconds.
    /// Positive `delta_seconds` moves note times earlier.
    #[inline(always)]
    pub fn shift_song_offset_seconds(&mut self, delta_seconds: f32) {
        if delta_seconds.abs() < f32::EPSILON {
            return;
        }
        if !self.bpms.is_empty() {
            self.native_song_offset_sec += delta_seconds;
            self.beat0_offset_ns = timing_ns_add_seconds(self.beat0_offset_ns, delta_seconds);
        }
        self.rebuild_speed_runtime();
    }

    /// Apply a pack/default-sync group shift without merging native float offsets.
    #[inline(always)]
    pub fn shift_group_offset_seconds(&mut self, delta_seconds: f32) {
        if delta_seconds.abs() < f32::EPSILON {
            return;
        }
        if !self.bpms.is_empty() {
            self.native_group_offset_sec += delta_seconds;
            self.beat0_offset_ns = timing_ns_add_seconds(self.beat0_offset_ns, delta_seconds);
        }
        self.rebuild_speed_runtime();
    }

    fn get_elapsed_time_internal(&self, starts: &GetBeatStarts, beat: f32) -> TimingNs {
        let mut start = *starts;
        self.get_elapsed_time_internal_mut(&mut start, beat, u32::MAX as usize, false)
    }

    fn get_beat_internal(
        &self,
        start: &mut GetBeatStarts,
        args: &mut GetBeatArgs,
        max_segment: usize,
    ) {
        let bpms = &self.bpms;
        let warps = &self.warps;
        let stops = &self.stops;
        let delays = &self.delays;

        let mut curr_segment = start.bpm_idx + start.warp_idx + start.stop_idx + start.delay_idx;
        let mut bpm = self.bpm_at_start(start);
        let mut bps = bpm / 60.0;
        while curr_segment < max_segment {
            let mut event_row = i32::MAX;
            let mut event_type = TimingEvent::NotFound;
            find_event(
                &mut event_row,
                &mut event_type,
                *start,
                0.0,
                false,
                bpms,
                warps,
                stops,
                delays,
            );
            if event_type == TimingEvent::NotFound {
                break;
            }
            let time_to_next_event_ns = if start.is_warping {
                0
            } else {
                timing_ns_from_seconds(note_row_to_beat(event_row - start.last_row) / bps)
            };
            let next_event_time_ns = start.last_time_ns.saturating_add(time_to_next_event_ns);
            if args.elapsed_time_ns < next_event_time_ns {
                break;
            }
            start.last_time_ns = next_event_time_ns;

            match event_type {
                TimingEvent::WarpDest => start.is_warping = false,
                TimingEvent::Bpm => {
                    bpm = bpms[start.bpm_idx].bpm;
                    bps = bpm / 60.0;
                    start.bpm_idx += 1;
                    curr_segment += 1;
                }
                TimingEvent::Delay | TimingEvent::StopDelay => {
                    let delay = delays[start.delay_idx];
                    let delay_end_ns = start
                        .last_time_ns
                        .saturating_add(timing_ns_from_seconds(delay.duration));
                    if args.elapsed_time_ns < delay_end_ns {
                        args.delay_out = true;
                        args.beat = delay.beat;
                        args.bpm_out = bpm;
                        start.last_row = event_row;
                        return;
                    }
                    start.last_time_ns = delay_end_ns;
                    start.delay_idx += 1;
                    curr_segment += 1;
                    if event_type == TimingEvent::Delay {
                        start.last_row = event_row;
                        continue;
                    }
                }
                TimingEvent::Stop => {
                    let stop = stops[start.stop_idx];
                    let stop_end_ns = start
                        .last_time_ns
                        .saturating_add(timing_ns_from_seconds(stop.duration));
                    if args.elapsed_time_ns < stop_end_ns {
                        args.freeze_out = true;
                        args.beat = stop.beat;
                        args.bpm_out = bpm;
                        start.last_row = event_row;
                        return;
                    }
                    start.last_time_ns = stop_end_ns;
                    start.stop_idx += 1;
                    curr_segment += 1;
                }
                TimingEvent::Warp => {
                    start.is_warping = true;
                    let warp = warps[start.warp_idx];
                    let warp_sum = warp.length + warp.beat;
                    if warp_sum > start.warp_destination {
                        start.warp_destination = warp_sum;
                    }
                    args.warp_begin_out = event_row;
                    args.warp_dest_out = start.warp_destination;
                    start.warp_idx += 1;
                    curr_segment += 1;
                }
                _ => {}
            }
            start.last_row = event_row;
        }
        if args.elapsed_time_ns == INVALID_TIMING_NS {
            args.elapsed_time_ns = start.last_time_ns;
        }
        let delta_seconds = timing_ns_delta_seconds(args.elapsed_time_ns, start.last_time_ns);
        args.beat = delta_seconds.mul_add(bps, note_row_to_beat(start.last_row));
        args.bpm_out = bpm;
    }

    fn get_elapsed_time_internal_mut(
        &self,
        start: &mut GetBeatStarts,
        beat: f32,
        max_segment: usize,
        continuous: bool,
    ) -> TimingNs {
        let bpms = &self.bpms;
        let warps = &self.warps;
        let stops = &self.stops;
        let delays = &self.delays;

        let mut curr_segment = start.bpm_idx + start.warp_idx + start.stop_idx + start.delay_idx;
        let mut bps = self.bpm_at_start(start) / 60.0;
        let find_marker = beat < f32::MAX;
        let marker_beat = if continuous && beat.is_finite() {
            (beat * ROWS_PER_BEAT as f32).ceil() / ROWS_PER_BEAT as f32
        } else {
            beat
        };

        while curr_segment < max_segment {
            let mut event_row = i32::MAX;
            let mut event_type = TimingEvent::NotFound;
            find_event(
                &mut event_row,
                &mut event_type,
                *start,
                marker_beat,
                find_marker,
                bpms,
                warps,
                stops,
                delays,
            );
            if event_type == TimingEvent::NotFound {
                break;
            }
            // A fractional marker precedes every segment at the next row.
            // Earlier stops/delays/warps have already been processed, avoiding
            // the discontinuity smearing caused by interpolating row times.
            if continuous && beat < note_row_to_beat(event_row) {
                let delta = if start.is_warping {
                    0
                } else {
                    timing_ns_from_seconds((beat - note_row_to_beat(start.last_row)) / bps)
                };
                return start.last_time_ns.saturating_add(delta);
            }
            let time_to_next_event_ns = if start.is_warping {
                0
            } else {
                timing_ns_from_seconds(note_row_to_beat(event_row - start.last_row) / bps)
            };
            if event_type == TimingEvent::Marker {
                return start.last_time_ns.saturating_add(time_to_next_event_ns);
            }
            start.last_time_ns = start.last_time_ns.saturating_add(time_to_next_event_ns);

            match event_type {
                TimingEvent::WarpDest => start.is_warping = false,
                TimingEvent::Bpm => {
                    bps = bpms[start.bpm_idx].bpm / 60.0;
                    start.bpm_idx += 1;
                    curr_segment += 1;
                }
                TimingEvent::Stop | TimingEvent::StopDelay => {
                    start.last_time_ns = start
                        .last_time_ns
                        .saturating_add(timing_ns_from_seconds(stops[start.stop_idx].duration));
                    start.stop_idx += 1;
                    curr_segment += 1;
                }
                TimingEvent::Delay => {
                    start.last_time_ns = start
                        .last_time_ns
                        .saturating_add(timing_ns_from_seconds(delays[start.delay_idx].duration));
                    start.delay_idx += 1;
                    curr_segment += 1;
                }
                TimingEvent::Warp => {
                    start.is_warping = true;
                    let warp = warps[start.warp_idx];
                    let warp_sum = warp.length + warp.beat;
                    if warp_sum > start.warp_destination {
                        start.warp_destination = warp_sum;
                    }
                    start.warp_idx += 1;
                    curr_segment += 1;
                }
                _ => {}
            }
            start.last_row = event_row;
        }
        start.last_time_ns
    }

    #[must_use]
    pub fn displayed_beat_is_identity(&self) -> bool {
        self.scroll_prefix.is_empty()
            || matches!(self.scroll_prefix.as_ref(), [segment]
                if segment.beat == 0.0 && segment.cum_displayed == 0.0 && segment.ratio == 1.0)
    }

    #[must_use]
    pub fn get_displayed_beat(&self, beat: f32) -> f32 {
        if self.scroll_prefix.is_empty() {
            return beat;
        }
        if beat < self.scroll_prefix[0].beat {
            let p = self.scroll_prefix[0];
            return (beat - p.beat) * p.ratio + p.cum_displayed;
        }
        let idx = self.scroll_prefix.partition_point(|p| p.beat <= beat);
        let i = idx.saturating_sub(1);
        let p = self.scroll_prefix[i];
        (beat - p.beat) * p.ratio + p.cum_displayed
    }

    #[inline]
    pub fn get_displayed_beat_cached(&self, beat: f32, cache: &mut DisplayedBeatCache) -> f32 {
        if self.scroll_prefix.is_empty() {
            return beat;
        }
        if !beat.is_finite() {
            return self.get_displayed_beat(beat);
        }
        if cache.next_prefix > self.scroll_prefix.len()
            || !cache.initialized
            || beat < cache.last_beat
        {
            cache.reset();
            if self.scroll_prefix.len() > 8 && self.scroll_prefix_sorted {
                // Initial queries and rewinds can start deep into a large table.
                // Keep this search in the reset branch, off the forward path.
                cache.next_prefix = self
                    .scroll_prefix
                    .partition_point(|prefix| prefix.beat <= beat);
            }
        }
        while cache.next_prefix < self.scroll_prefix.len()
            && self.scroll_prefix[cache.next_prefix].beat <= beat
        {
            cache.next_prefix += 1;
        }
        cache.last_beat = beat;
        cache.initialized = true;

        let prefix = if cache.next_prefix == 0 {
            self.scroll_prefix[0]
        } else {
            self.scroll_prefix[cache.next_prefix - 1]
        };
        (beat - prefix.beat) * prefix.ratio + prefix.cum_displayed
    }

    #[inline]
    #[must_use]
    pub fn get_speed_multiplier(&self, beat: f32, time: f32) -> f32 {
        if self.speeds.is_empty() {
            return 1.0;
        }
        if !beat.is_finite() || !time.is_finite() {
            return self.get_speed_multiplier_ns(beat, timing_ns_from_seconds(time));
        }
        // Native speed selection rounds the query beat to a note row.
        let row = beat_to_note_row(beat);
        let pos = self
            .speeds
            .partition_point(|seg| beat_to_note_row(seg.beat) <= row);
        let index = pos.saturating_sub(1);
        let seg = self.speeds[index];
        let rt = self.speed_runtime[index];
        if index == 0 && seg.delay > 0.0 && time < rt.start_time {
            return 1.0;
        }
        if rt.end_time >= time && (index > 0 || seg.delay > 0.0) {
            let duration = rt.end_time - rt.start_time;
            let progress = if duration == 0.0 {
                1.0
            } else {
                (time - rt.start_time) / duration
            };
            // Keep the native subtraction, product and sum rounding, including
            // zero-duration transitions at their endpoint.
            return rt.prev_ratio + progress * -(rt.prev_ratio - seg.ratio);
        }
        seg.ratio
    }

    #[inline]
    #[must_use]
    pub fn get_speed_multiplier_ns(&self, beat: f32, time_ns: i64) -> f32 {
        if self.speeds.is_empty() {
            return 1.0;
        }
        let pos = self.speeds.partition_point(|seg| seg.beat <= beat);
        let Some(i) = pos.checked_sub(1) else {
            let first = self.speeds[0];
            if beat.is_finite() && first.delay <= 0.0 {
                return first.ratio;
            }
            return 1.0;
        };
        let seg = self.speeds[i];
        // Instantaneous changes need neither a time conversion nor runtime data.
        if seg.delay <= 0.0 {
            return seg.ratio;
        }
        // Construction and every offset update build one runtime per speed.
        let rt = self.speed_runtime[i];

        if time_ns >= rt.end_time_ns {
            return seg.ratio;
        }
        if time_ns < rt.start_time_ns {
            return rt.prev_ratio;
        }
        let duration_seconds = timing_ns_delta_seconds(rt.end_time_ns, rt.start_time_ns);
        if duration_seconds <= 0.0 {
            return seg.ratio;
        }
        let progress = timing_ns_delta_seconds(time_ns, rt.start_time_ns) / duration_seconds;
        (seg.ratio - rt.prev_ratio).mul_add(progress, rt.prev_ratio)
    }
}

fn find_event(
    event_row: &mut i32,
    event_type: &mut TimingEvent,
    start: GetBeatStarts,
    beat: f32,
    find_marker: bool,
    bpms: &[BpmPoint],
    warps: &[WarpSegment],
    stops: &[StopSegment],
    delays: &[DelaySegment],
) {
    if start.is_warping && beat_to_note_row(start.warp_destination) < *event_row {
        *event_row = beat_to_note_row(start.warp_destination);
        *event_type = TimingEvent::WarpDest;
    }
    if start.bpm_idx < bpms.len() && beat_to_note_row(bpms[start.bpm_idx].beat) < *event_row {
        *event_row = beat_to_note_row(bpms[start.bpm_idx].beat);
        *event_type = TimingEvent::Bpm;
    }
    if start.delay_idx < delays.len() && beat_to_note_row(delays[start.delay_idx].beat) < *event_row
    {
        *event_row = beat_to_note_row(delays[start.delay_idx].beat);
        *event_type = TimingEvent::Delay;
    }
    if find_marker && beat_to_note_row(beat) < *event_row {
        *event_row = beat_to_note_row(beat);
        *event_type = TimingEvent::Marker;
    }
    if start.stop_idx < stops.len() && beat_to_note_row(stops[start.stop_idx].beat) < *event_row {
        let tmp_row = *event_row;
        *event_row = beat_to_note_row(stops[start.stop_idx].beat);
        *event_type = if tmp_row == *event_row {
            TimingEvent::StopDelay
        } else {
            TimingEvent::Stop
        };
    }
    if start.warp_idx < warps.len() && beat_to_note_row(warps[start.warp_idx].beat) < *event_row {
        *event_row = beat_to_note_row(warps[start.warp_idx].beat);
        *event_type = TimingEvent::Warp;
    }
}

// ------------------ Timing Stats + Graph Prep (Histogram & Scatter) ------------------

#[derive(Copy, Clone, Debug, Default)]
pub struct TimingStats {
    pub mean_abs_ms: f32,
    pub mean_ms: f32,
    pub stddev_ms: f32,
    pub max_abs_ms: f32,
}

const LIVE_TIMING_RECENT: usize = 64;

#[derive(Copy, Clone, Debug, Default)]
pub struct LiveTimingSnapshot {
    pub recent: TimingStats,
    pub all: TimingStats,
}

#[derive(Copy, Clone, Debug)]
pub struct LiveTimingStats {
    all_sum_abs_ms: f32,
    all_sum_ms: f32,
    all_sum_sq_ms: f32,
    all_max_abs_ms: f32,
    all_count: u32,
    recent_errors_ms: [f32; LIVE_TIMING_RECENT],
    recent_next: usize,
    recent_len: usize,
    recent_sum_abs_ms: f32,
    recent_sum_ms: f32,
    recent_sum_sq_ms: f32,
}

impl Default for LiveTimingStats {
    fn default() -> Self {
        Self {
            all_sum_abs_ms: 0.0,
            all_sum_ms: 0.0,
            all_sum_sq_ms: 0.0,
            all_max_abs_ms: 0.0,
            all_count: 0,
            recent_errors_ms: [0.0; LIVE_TIMING_RECENT],
            recent_next: 0,
            recent_len: 0,
            recent_sum_abs_ms: 0.0,
            recent_sum_ms: 0.0,
            recent_sum_sq_ms: 0.0,
        }
    }
}

#[inline(always)]
fn stats_from_sums(
    count: u32,
    sum_ms: f32,
    sum_abs_ms: f32,
    sum_sq_ms: f32,
    max_abs_ms: f32,
) -> TimingStats {
    if count == 0 {
        return TimingStats::default();
    }
    let count_f = count as f32;
    let mean_ms = sum_ms / count_f;
    let mean_abs_ms = sum_abs_ms / count_f;
    let variance = mean_ms.mul_add(-mean_ms, sum_sq_ms / count_f).max(0.0);
    TimingStats {
        mean_abs_ms,
        mean_ms,
        stddev_ms: variance.sqrt(),
        max_abs_ms,
    }
}

pub fn timing_stats_from_offsets<I>(offsets_ms: I) -> TimingStats
where
    I: IntoIterator<Item = f32>,
{
    let mut stats = TimingStatsAccum::default();
    for offset_ms in offsets_ms {
        stats.record(offset_ms);
    }
    stats.finish()
}

/// Incremental timing statistics for callers already traversing their data.
#[derive(Copy, Clone, Debug, Default)]
pub struct TimingStatsAccum {
    count: u32,
    sum_ms: f32,
    sum_abs_ms: f32,
    sum_sq_ms: f32,
    max_abs_ms: f32,
}

impl TimingStatsAccum {
    #[inline(always)]
    pub fn record(&mut self, offset_ms: f32) {
        if !offset_ms.is_finite() {
            return;
        }
        let abs = offset_ms.abs();
        self.count = self.count.saturating_add(1);
        self.sum_ms += offset_ms;
        self.sum_abs_ms += abs;
        self.sum_sq_ms = offset_ms.mul_add(offset_ms, self.sum_sq_ms);
        self.max_abs_ms = self.max_abs_ms.max(abs);
    }

    #[inline(always)]
    #[must_use]
    pub fn finish(self) -> TimingStats {
        stats_from_sums(
            self.count,
            self.sum_ms,
            self.sum_abs_ms,
            self.sum_sq_ms,
            self.max_abs_ms,
        )
    }
}

#[inline(always)]
pub fn record_live_timing_stats(stats: &mut LiveTimingStats, judgment: &Judgment) {
    if judgment.grade == JudgeGrade::Miss {
        return;
    }

    let e = judgment.time_error_ms;
    let abs = e.abs();
    let sq = e * e;
    stats.all_sum_ms += e;
    stats.all_sum_abs_ms += abs;
    stats.all_sum_sq_ms += sq;
    stats.all_max_abs_ms = stats.all_max_abs_ms.max(abs);
    stats.all_count = stats.all_count.saturating_add(1);

    if stats.recent_len == LIVE_TIMING_RECENT {
        let old = stats.recent_errors_ms[stats.recent_next];
        stats.recent_sum_ms -= old;
        stats.recent_sum_abs_ms -= old.abs();
        stats.recent_sum_sq_ms = old.mul_add(-old, stats.recent_sum_sq_ms);
    } else {
        stats.recent_len += 1;
    }
    stats.recent_errors_ms[stats.recent_next] = e;
    stats.recent_sum_ms += e;
    stats.recent_sum_abs_ms += abs;
    stats.recent_sum_sq_ms += sq;
    stats.recent_next = (stats.recent_next + 1) % LIVE_TIMING_RECENT;
}

#[inline(always)]
#[must_use]
pub fn live_timing_stats_snapshot(stats: &LiveTimingStats) -> LiveTimingSnapshot {
    let mut recent_max_abs = 0.0_f32;
    for e in stats.recent_errors_ms.iter().take(stats.recent_len) {
        recent_max_abs = recent_max_abs.max(e.abs());
    }
    LiveTimingSnapshot {
        recent: stats_from_sums(
            stats.recent_len as u32,
            stats.recent_sum_ms,
            stats.recent_sum_abs_ms,
            stats.recent_sum_sq_ms,
            recent_max_abs,
        ),
        all: stats_from_sums(
            stats.all_count,
            stats.all_sum_ms,
            stats.all_sum_abs_ms,
            stats.all_sum_sq_ms,
            stats.all_max_abs_ms,
        ),
    }
}

#[inline(always)]
fn for_each_row_final_judgment<F>(notes: &[Note], mut f: F)
where
    F: FnMut(&Judgment),
{
    let mut idx: usize = 0;
    while idx < notes.len() {
        let row_index = notes[idx].row_index;
        let mut chosen = judgeable_result(&notes[idx]);
        idx += 1;
        // Select the result while finding the row end, without rescanning it.
        while idx < notes.len() && notes[idx].row_index == row_index {
            if let Some(candidate) = judgeable_result(&notes[idx]) {
                judgment::select_row_final_judgment(&mut chosen, candidate);
            }
            idx += 1;
        }

        if let Some(j) = chosen {
            f(j);
        }
    }
}

#[inline(always)]
const fn judgeable_result(note: &Note) -> Option<&Judgment> {
    if note.is_fake || !note.can_be_judged || matches!(note.note_type, NoteType::Mine) {
        None
    } else {
        note.result.as_ref()
    }
}

#[inline(always)]
#[must_use]
pub fn compute_note_timing_stats(notes: &[Note]) -> TimingStats {
    let mut stats = StatsAccum::default();
    for_each_row_final_judgment(notes, |j| {
        if j.grade != JudgeGrade::Miss {
            stats.add(j.time_error_ms);
        }
    });
    stats.finish_stats()
}

/// Per-column / per-foot breakdown of timing offsets, used by the
/// per-arrow timing pane on the evaluation screen.
///
/// `per_column` has one entry per column on the player's pad (e.g. 4 for
/// dance-single). `left_foot` / `right_foot` use real foot parity when a
/// per-note map is supplied. When parity is unavailable, the foot falls back
/// to a simple alternation heuristic: a step on the outermost-left column
/// forces the left foot, a step on the outermost-right column forces the right
/// foot, and anything else flips the foot from the previous row.
#[derive(Clone, Debug, Default)]
pub struct ArrowTimingStats {
    pub per_column: Vec<ArrowTimingBucket>,
    pub left_foot: ArrowTimingBucket,
    pub right_foot: ArrowTimingBucket,
}

#[derive(Copy, Clone, Debug, Default)]
pub struct ArrowTimingBucket {
    pub count: u32,
    pub stats: TimingStats,
}

#[derive(Copy, Clone, Default)]
struct StatsAccum {
    count: u32,
    sum_ms: f32,
    sum_abs_ms: f32,
    sum_sq_diff_ms: f32,
    max_abs_ms: f32,
    mean_ms: f32, // running mean (Welford) for stable variance accumulation
}

impl StatsAccum {
    #[inline(always)]
    fn add(&mut self, e_ms: f32) {
        self.count = self.count.saturating_add(1);
        let n = self.count as f32;
        self.sum_ms += e_ms;
        self.sum_abs_ms += e_ms.abs();
        let abs = e_ms.abs();
        if abs > self.max_abs_ms {
            self.max_abs_ms = abs;
        }
        // Welford's online variance: maintains numerical stability and lets
        // us emit per-bucket stats without making a second pass over notes.
        let delta = e_ms - self.mean_ms;
        self.mean_ms += delta / n;
        let delta2 = e_ms - self.mean_ms;
        self.sum_sq_diff_ms = delta.mul_add(delta2, self.sum_sq_diff_ms);
    }

    #[inline(always)]
    fn finish_stats(self) -> TimingStats {
        if self.count == 0 {
            return TimingStats::default();
        }
        let n = self.count as f32;
        let mean_ms = self.sum_ms / n;
        let mean_abs_ms = self.sum_abs_ms / n;
        let variance = (self.sum_sq_diff_ms / n).max(0.0);
        TimingStats {
            mean_abs_ms,
            mean_ms,
            stddev_ms: variance.sqrt(),
            max_abs_ms: self.max_abs_ms,
        }
    }

    #[inline(always)]
    fn finish(self) -> ArrowTimingBucket {
        ArrowTimingBucket {
            count: self.count,
            stats: self.finish_stats(),
        }
    }
}

#[inline(always)]
pub fn compute_arrow_timing_stats(
    notes: &[Note],
    col_offset: usize,
    cols_per_player: usize,
    foot_by_note: Option<&std::collections::HashMap<(usize, usize), ScatterFoot>>,
) -> ArrowTimingStats {
    // Gameplay's lane domain is fixed, so keep the temporary accumulators on
    // the stack and allocate only the returned buckets. The heap fallback
    // preserves this public helper's behavior for out-of-domain callers.
    let mut stack_columns = [StatsAccum::default(); MAX_COLS];
    let mut heap_columns = Vec::new();
    let per_column: &mut [StatsAccum] = if cols_per_player <= MAX_COLS {
        &mut stack_columns[..cols_per_player]
    } else {
        heap_columns.resize(cols_per_player, StatsAccum::default());
        &mut heap_columns
    };
    let mut left = StatsAccum::default();
    let mut right = StatsAccum::default();

    let mut foot_left = false;
    let mut idx = 0usize;
    let len = notes.len();
    while idx < len {
        let row_index = notes[idx].row_index;
        let row_start = idx;

        // Direction code: 1 = leftmost column, `cols_per_player` = rightmost
        // column, anything else is a chord. Select the row judgment during the
        // same scan, then attribute its offset to each arrow in one final pass.
        let mut direction_code: u32 = 0;
        let mut row_judgment = None;
        while idx < len && notes[idx].row_index == row_index {
            let note = &notes[idx];
            if !note.is_fake && note.can_be_judged && !matches!(note.note_type, NoteType::Mine) {
                if let Some(judgment) = note.result.as_ref() {
                    judgment::select_row_final_judgment(&mut row_judgment, judgment);
                }
                if let Some(code) = local_direction_code(note, col_offset, cols_per_player) {
                    direction_code = direction_code.saturating_add(u32::from(code));
                }
            }
            idx += 1;
        }

        // Fallback alternation runs even for rows whose final judgment is a
        // Miss, so foot assignments stay consistent when parity is unavailable.
        let leftmost = 1u32;
        let rightmost = cols_per_player as u32;
        if direction_code == leftmost {
            foot_left = true;
        } else if direction_code == rightmost {
            foot_left = false;
        } else if direction_code > 0 {
            foot_left = !foot_left;
        }

        let Some(j) = row_judgment else {
            continue;
        };
        if j.grade == JudgeGrade::Miss {
            continue;
        }

        let e = j.time_error_ms;

        // Per-column: each judgeable tap note in the row gets attributed
        // to its own column, but they all share the row's aggregated offset,
        // so chord arrows count once per arrow. Each arrow's foot comes from
        // real parity when available, else the row's alternated foot.
        for note in &notes[row_start..idx] {
            if judgeable_result(note).is_none() {
                continue;
            }
            if let Some(code) = local_direction_code(note, col_offset, cols_per_player) {
                let col = (code as usize).saturating_sub(1);
                if col < cols_per_player {
                    per_column[col].add(e);
                    let use_left = match foot_by_note
                        .and_then(|map| map.get(&(note.row_index, note.column)))
                    {
                        Some(ScatterFoot::Left) => true,
                        Some(ScatterFoot::Right) => false,
                        _ => foot_left,
                    };
                    if use_left {
                        left.add(e);
                    } else {
                        right.add(e);
                    }
                }
            }
        }
    }

    let mut buckets = Vec::with_capacity(cols_per_player);
    buckets.extend(per_column.iter().copied().map(StatsAccum::finish));
    ArrowTimingStats {
        per_column: buckets,
        left_foot: left.finish(),
        right_foot: right.finish(),
    }
}

/// Left/right foot placement supplied by the chart parity layer.
///
/// `Both` represents rows where both feet step (such as jumps), while
/// `Unknown` means parity was unavailable for the row.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ScatterFoot {
    #[default]
    Unknown,
    Left,
    Right,
    Both,
}

#[derive(Copy, Clone, Debug)]
pub struct ScatterPoint {
    pub time_sec: f32,
    pub offset_ms: Option<f32>, // None for Miss
    // Arrow Cloud-style "direction" code: 1..4 for L/D/U/R, other values for jumps/chords.
    pub direction_code: u8,
    pub miss_because_held: bool,
    /// Source note-row index, used to join chart parity onto this point.
    pub row_index: usize,
    /// Quantization bucket of the representative note (0=4th .. 8=192nd).
    pub quantization_idx: u8,
    /// Foot placement for the by-foot scatter plot.
    pub parity_foot: ScatterFoot,
}

#[derive(Clone, Debug, Default)]
pub struct HistogramMs {
    pub bins: Vec<(i32, u32)>,     // raw counts (bin_ms, count), sorted by bin
    pub smoothed: Vec<(i32, f32)>, // Gaussian-smoothed counts (bin_ms, value)
    pub max_count: u32,            // peak of raw counts
    pub worst_observed_ms: f32,    // max |offset| actually observed
    pub worst_window_ms: f32,      // for scaling (-worst..+worst)
}

const HIST_BIN_MS: f32 = 1.0; // 1ms bins, like Simply Love using 0.001s
// Gaussian-like kernel used by Simply Love to soften the histogram
const GAUSS7: [f32; 7] = [0.045, 0.090, 0.180, 0.370, 0.180, 0.090, 0.045];

#[inline(always)]
fn local_direction_code(note: &Note, col_offset: usize, cols_per_player: usize) -> Option<u8> {
    if note.column < col_offset {
        return None;
    }
    let local = note.column - col_offset;
    if local >= cols_per_player {
        return None;
    }
    let code = local.saturating_add(1).min(u8::MAX as usize) as u8;
    Some(code)
}

/// Builds one point per judged row. `foot_by_row`, when supplied, must be
/// sorted by ascending row index so parity joins remain a single linear pass.
#[inline(always)]
#[must_use]
pub fn build_scatter_points(
    notes: &[Note],
    note_time_cache_ns: &[i64],
    col_offset: usize,
    cols_per_player: usize,
    foot_by_row: Option<&[(usize, ScatterFoot)]>,
) -> Vec<ScatterPoint> {
    let mut out = Vec::with_capacity(notes.len());
    visit_scatter_points(
        notes,
        note_time_cache_ns,
        col_offset,
        cols_per_player,
        foot_by_row,
        |point| out.push(point),
    );
    out
}

/// Visits one point per judged row without allocating a scatter buffer.
/// Callers can consume points directly or write into their own reusable buffer.
/// `foot_by_row` follows the sorted-row contract of [`build_scatter_points`].
#[inline(always)]
pub fn visit_scatter_points(
    notes: &[Note],
    note_time_cache_ns: &[i64],
    col_offset: usize,
    cols_per_player: usize,
    foot_by_row: Option<&[(usize, ScatterFoot)]>,
    mut visit: impl FnMut(ScatterPoint),
) {
    debug_assert!(foot_by_row.is_none_or(|rows| rows.windows(2).all(|pair| pair[0].0 < pair[1].0)));
    let mut row_start = 0usize;
    let mut foot_row_idx = 0usize;

    while row_start < notes.len() {
        let row = notes[row_start].row_index;
        let parity_foot = if let Some(rows) = foot_by_row {
            while foot_row_idx < rows.len() && rows[foot_row_idx].0 < row {
                foot_row_idx += 1;
            }
            rows.get(foot_row_idx)
                .filter(|(foot_row, _)| *foot_row == row)
                .map(|(_, foot)| *foot)
                .unwrap_or_default()
        } else {
            ScatterFoot::Unknown
        };

        let mut row_judgment = None;
        let mut representative_ix: Option<usize> = None;
        let mut direction_code = 0u8;
        let mut row_end = row_start;
        // Collect the row's display fields during the boundary scan.
        while row_end < notes.len() && notes[row_end].row_index == row {
            let i = row_end;
            let n = &notes[i];
            row_end += 1;
            if n.is_fake || !n.can_be_judged || matches!(n.note_type, NoteType::Mine) {
                continue;
            }
            if let Some(judgment) = n.result.as_ref() {
                judgment::select_row_final_judgment(&mut row_judgment, judgment);
                representative_ix.get_or_insert(i);
            }
            if let Some(code) = local_direction_code(n, col_offset, cols_per_player) {
                direction_code = direction_code.saturating_add(code);
            }
        }

        let Some(judgment) = row_judgment else {
            row_start = row_end;
            continue;
        };
        let Some(idx) = representative_ix else {
            row_start = row_end;
            continue;
        };
        let t = note_time_cache_ns
            .get(idx)
            .copied()
            .map(|time_ns| (time_ns as f64 * 1.0e-9) as f32)
            .unwrap_or(0.0);
        let offset_ms = if judgment.grade == JudgeGrade::Miss {
            None
        } else {
            Some(judgment.time_error_ms)
        };

        visit(ScatterPoint {
            time_sec: t,
            offset_ms,
            direction_code,
            miss_because_held: judgment.grade == JudgeGrade::Miss && judgment.miss_because_held,
            row_index: row,
            quantization_idx: notes[idx].quantization_idx,
            parity_foot,
        });

        row_start = row_end;
    }
}

#[inline(always)]
fn bin_index_ms(v_ms: f32) -> i32 {
    // Mirror Simply Love behavior: floor to 1ms steps, with negative going more negative
    (v_ms / HIST_BIN_MS).floor() as i32
}

#[derive(Copy, Clone, Debug)]
struct HistMeta {
    max_abs: f32,
    worst_window_ix: usize,
    worst_observed_bin_abs: i32,
}

#[derive(Copy, Clone, Debug)]
struct HistScan {
    meta: HistMeta,
    min_bin: i32,
    max_bin: i32,
    count: usize,
    all_fast: bool,
}

#[derive(Clone, Debug, Default)]
struct HistCounts<'a> {
    bins: Vec<(i32, u32)>,
    dense: Cow<'a, [u32]>,
    min_bin: i32,
    max_count: u32,
}

const MAX_DENSE_HIST_SPAN: i32 = 4096;
const FAST_HIST_MIN_BIN: i32 = -512;
const FAST_HIST_BINS: usize = 1024;

#[inline(always)]
const fn hist_window_ix(grade: JudgeGrade) -> usize {
    match grade {
        JudgeGrade::Fantastic => 0,
        JudgeGrade::Excellent => 1,
        JudgeGrade::Great => 2,
        JudgeGrade::Decent => 3,
        JudgeGrade::WayOff => 4,
        JudgeGrade::Miss => 2,
    }
}

fn scan_hist_bins(notes: &[Note], fast_counts: &mut [u32; FAST_HIST_BINS]) -> HistScan {
    let mut scan = HistScan {
        meta: HistMeta {
            max_abs: 0.0,
            worst_window_ix: hist_window_ix(JudgeGrade::Great),
            worst_observed_bin_abs: 0,
        },
        min_bin: i32::MAX,
        max_bin: i32::MIN,
        count: 0,
        all_fast: true,
    };

    for_each_row_final_judgment(notes, |judgment| {
        if judgment.grade != JudgeGrade::Miss {
            let bin = bin_index_ms(judgment.time_error_ms);
            scan.min_bin = scan.min_bin.min(bin);
            scan.max_bin = scan.max_bin.max(bin);
            scan.count += 1;
            let fast_index = i64::from(bin) - i64::from(FAST_HIST_MIN_BIN);
            if fast_index >= 0 && fast_index < FAST_HIST_BINS as i64 {
                fast_counts[fast_index as usize] += 1;
            } else {
                scan.all_fast = false;
            }
            scan.meta.max_abs = scan.meta.max_abs.max(judgment.time_error_ms.abs());
            scan.meta.worst_window_ix = scan
                .meta
                .worst_window_ix
                .max(hist_window_ix(judgment.grade));
            scan.meta.worst_observed_bin_abs =
                scan.meta.worst_observed_bin_abs.max(bin.saturating_abs());
        }
    });

    scan
}

fn pack_hist_counts(mut seen_bins: Vec<i32>) -> HistCounts<'static> {
    if seen_bins.is_empty() {
        return HistCounts::default();
    }

    seen_bins.sort_unstable();
    let min_bin = seen_bins[0];
    let max_bin = *seen_bins.last().unwrap_or(&min_bin);
    let span = max_bin - min_bin + 1;
    let mut counts = HistCounts {
        bins: Vec::with_capacity(seen_bins.len().min(span as usize)),
        dense: if span <= MAX_DENSE_HIST_SPAN {
            Cow::Owned(vec![0; span as usize])
        } else {
            Cow::Borrowed(&[])
        },
        min_bin,
        max_count: 0,
    };

    let mut prev = min_bin;
    let mut run_count = 0u32;
    for bin in seen_bins {
        if !counts.dense.is_empty() {
            counts.dense.to_mut()[(bin - min_bin) as usize] += 1;
        }
        if bin == prev {
            run_count += 1;
            continue;
        }
        counts.max_count = counts.max_count.max(run_count);
        counts.bins.push((prev, run_count));
        prev = bin;
        run_count = 1;
    }

    counts.max_count = counts.max_count.max(run_count);
    counts.bins.push((prev, run_count));
    counts
}

fn pack_dense_hist_counts(
    dense: Cow<'_, [u32]>,
    min_bin: i32,
    bin_capacity: usize,
) -> HistCounts<'_> {
    let mut bins = Vec::with_capacity(bin_capacity.min(dense.len()));
    let mut max_count = 0;
    for (offset, &count) in dense.iter().enumerate() {
        if count == 0 {
            continue;
        }
        max_count = max_count.max(count);
        bins.push((min_bin.saturating_add(offset as i32), count));
    }
    HistCounts {
        bins,
        dense,
        min_bin,
        max_count,
    }
}

fn count_hist_bins<'a>(
    notes: &[Note],
    scan: HistScan,
    fast_counts: &'a [u32; FAST_HIST_BINS],
) -> HistCounts<'a> {
    if scan.count == 0 {
        return HistCounts::default();
    }
    if scan.all_fast {
        let start = (scan.min_bin - FAST_HIST_MIN_BIN) as usize;
        let end = (scan.max_bin - FAST_HIST_MIN_BIN) as usize + 1;
        // The caller keeps its counting array alive through smoothing. Borrow
        // those counts instead of allocating and copying an identical table.
        return pack_dense_hist_counts(
            Cow::Borrowed(&fast_counts[start..end]),
            scan.min_bin,
            scan.count,
        );
    }
    let span = i64::from(scan.max_bin) - i64::from(scan.min_bin) + 1;
    if span > i64::from(MAX_DENSE_HIST_SPAN) {
        let mut bins = Vec::with_capacity(scan.count);
        for_each_row_final_judgment(notes, |judgment| {
            if judgment.grade != JudgeGrade::Miss {
                bins.push(bin_index_ms(judgment.time_error_ms));
            }
        });
        return pack_hist_counts(bins);
    }

    let mut dense = vec![0u32; span as usize];
    for_each_row_final_judgment(notes, |judgment| {
        if judgment.grade != JudgeGrade::Miss {
            let bin = bin_index_ms(judgment.time_error_ms);
            dense[(i64::from(bin) - i64::from(scan.min_bin)) as usize] += 1;
        }
    });
    pack_dense_hist_counts(Cow::Owned(dense), scan.min_bin, scan.count)
}

fn smooth_hist_counts(counts: &HistCounts<'_>, worst_window_bin: i32) -> Vec<(i32, f32)> {
    if counts.max_count == 0 {
        return zero_hist_samples(worst_window_bin);
    }
    // Select a lookup once, outside the smoothing loop. Resolve Cow once too,
    // so dense samples retain direct slice access without ownership branches.
    let dense = counts.dense.as_ref();
    if !dense.is_empty() {
        return smooth_hist_samples(worst_window_bin, |bin| {
            let index = bin - counts.min_bin;
            if index >= 0 && (index as usize) < dense.len() {
                dense[index as usize]
            } else {
                0
            }
        });
    }
    // Clamped sample positions never decrease. Skip an out-of-window prefix
    // once, then visit each sparse bin at most once.
    let mut next = if worst_window_bin < 0 {
        0
    } else {
        counts
            .bins
            .partition_point(|&(bin, _)| bin < -worst_window_bin)
    };
    smooth_hist_samples(worst_window_bin, |bin| {
        while next < counts.bins.len() && counts.bins[next].0 < bin {
            next += 1;
        }
        if next < counts.bins.len() && counts.bins[next].0 == bin {
            counts.bins[next].1
        } else {
            0
        }
    })
}

#[cold]
#[inline(never)]
fn zero_hist_samples(worst_window_bin: i32) -> Vec<(i32, f32)> {
    let mut smoothed = Vec::with_capacity((worst_window_bin * 2 + 1).max(1) as usize);
    if worst_window_bin >= 0 {
        smoothed.extend((-worst_window_bin..=worst_window_bin).map(|bin| (bin, 0.0)));
    }
    smoothed
}

fn smooth_hist_samples(
    worst_window_bin: i32,
    mut count_at: impl FnMut(i32) -> u32,
) -> Vec<(i32, f32)> {
    let mut smoothed = Vec::with_capacity((worst_window_bin * 2 + 1).max(1) as usize);
    if worst_window_bin < 0 {
        return smoothed;
    }
    let mut samples: [f32; 7] = std::array::from_fn(|index| {
        let sample =
            (-worst_window_bin + (index as i32 - 3)).clamp(-worst_window_bin, worst_window_bin);
        count_at(sample) as f32
    });
    for bin in -worst_window_bin..=worst_window_bin {
        let mut y = 0.0_f32;
        for (sample, weight) in samples.into_iter().zip(GAUSS7) {
            y = sample.mul_add(weight, y);
        }
        smoothed.push((bin, y));
        if bin < worst_window_bin {
            // Adjacent points share six counts. Retain the original FMA order
            // and edge clamping, but look up and convert only the entering bin.
            samples.rotate_left(1);
            let sample = (bin + 4).clamp(-worst_window_bin, worst_window_bin);
            samples[6] = count_at(sample) as f32;
        }
    }
    smoothed
}

#[inline(always)]
#[must_use]
pub fn build_histogram_ms(notes: &[Note]) -> HistogramMs {
    let mut fast_counts = [0u32; FAST_HIST_BINS];
    let scan = scan_hist_bins(notes, &mut fast_counts);
    let counts = count_hist_bins(notes, scan, &fast_counts);
    let worst_window_ms = effective_windows_ms()[scan.meta.worst_window_ix];
    let worst_window_bin = (worst_window_ms / HIST_BIN_MS).round() as i32;
    let smoothed = smooth_hist_counts(&counts, worst_window_bin);

    HistogramMs {
        bins: counts.bins,
        smoothed,
        max_count: counts.max_count,
        worst_observed_ms: (scan.meta.worst_observed_bin_abs as f32) * HIST_BIN_MS,
        worst_window_ms: worst_window_ms.max(scan.meta.max_abs),
    }
}

#[must_use]
pub fn merge_histograms_ms(histograms: &[HistogramMs]) -> HistogramMs {
    merge_histograms_ms_iter(histograms.iter())
}

pub fn merge_histograms_ms_iter<'a, I>(histograms: I) -> HistogramMs
where
    I: Clone + Iterator<Item = &'a HistogramMs>,
{
    // Find the bounds and output capacity in one pass. Histogram inputs may
    // contain unordered bins, so inspect every bin rather than only endpoints.
    let mut bin_capacity = 0usize;
    let mut min_bin = i32::MAX;
    let mut max_bin = i32::MIN;
    let mut worst_observed_ms = 0.0_f32;
    let mut worst_window_ms = 0.0_f32;
    for histogram in histograms.clone() {
        worst_observed_ms = worst_observed_ms.max(histogram.worst_observed_ms);
        worst_window_ms = worst_window_ms.max(histogram.worst_window_ms);
        bin_capacity += histogram.bins.len();
        for &(bin, _) in &histogram.bins {
            min_bin = min_bin.min(bin);
            max_bin = max_bin.max(bin);
        }
    }
    if bin_capacity == 0 {
        return HistogramMs::default();
    }
    let span = i64::from(max_bin) - i64::from(min_bin) + 1;
    // Allocate stack scratch only once nonempty input is known. It remains
    // alive until smoothing finishes, so dense counts can borrow it safely.
    let mut scratch = [0u32; FAST_HIST_BINS];
    let counts = if span <= i64::from(MAX_DENSE_HIST_SPAN) {
        let mut owned = Vec::new();
        let dense = if span as usize <= scratch.len() {
            &mut scratch[..span as usize]
        } else {
            owned = vec![0u32; span as usize];
            &mut owned[..]
        };
        for histogram in histograms {
            for &(bin, count) in &histogram.bins {
                dense[(i64::from(bin) - i64::from(min_bin)) as usize] += count;
            }
        }
        let dense = if span as usize <= scratch.len() {
            Cow::Borrowed(&scratch[..span as usize])
        } else {
            Cow::Owned(owned)
        };
        pack_dense_hist_counts(dense, min_bin, bin_capacity)
    } else {
        let mut bins = Vec::with_capacity(bin_capacity);
        for histogram in histograms {
            bins.extend_from_slice(&histogram.bins);
        }
        bins.sort_unstable_by_key(|&(bin, _)| bin);
        // Coalesce in the sorted allocation; a second equally sized vector adds
        // no useful storage and would copy every retained pair again.
        bins.dedup_by(|current, previous| {
            if current.0 == previous.0 {
                previous.1 += current.1;
                true
            } else {
                false
            }
        });
        let max_count = bins.iter().map(|&(_, count)| count).max().unwrap_or(0);
        HistCounts {
            bins,
            dense: Cow::Borrowed(&[]),
            min_bin,
            max_count,
        }
    };

    let worst_window_ms = worst_window_ms
        .max(worst_observed_ms)
        .max(effective_windows_ms()[1]);
    let worst_window_bin = (worst_window_ms / HIST_BIN_MS).round().max(1.0) as i32;
    let smoothed = smooth_hist_counts(&counts, worst_window_bin);

    HistogramMs {
        bins: counts.bins,
        smoothed,
        max_count: counts.max_count,
        worst_observed_ms,
        worst_window_ms,
    }
}

// ----------------------------- FA+ / Window Counts -----------------------------

#[derive(Copy, Clone, Debug, Default)]
pub struct WindowCounts {
    pub w0: u32,
    pub w1: u32,
    pub w2: u32,
    pub w3: u32,
    pub w4: u32,
    pub w5: u32,
    pub miss: u32,
}

#[inline(always)]
#[must_use]
pub fn compute_window_counts(notes: &[Note]) -> WindowCounts {
    compute_window_counts_blue_ms(notes, FA_PLUS_W0_MS)
}

#[inline(always)]
#[must_use]
pub fn compute_window_counts_10ms_blue(notes: &[Note]) -> WindowCounts {
    compute_window_counts_blue_ms(notes, FA_PLUS_W010_MS)
}

#[inline(always)]
#[must_use]
pub fn compute_window_counts_blue_ms(notes: &[Note], blue_window_ms: f32) -> WindowCounts {
    let mut out = WindowCounts::default();
    let split_ms = if blue_window_ms.is_finite() && blue_window_ms > 0.0 {
        blue_window_ms
    } else {
        FA_PLUS_W010_MS
    };

    for_each_row_final_judgment(notes, |j| match j.grade {
        JudgeGrade::Fantastic => {
            if j.time_error_ms.abs() <= split_ms {
                out.w0 = out.w0.saturating_add(1);
            } else {
                out.w1 = out.w1.saturating_add(1);
            }
        }
        JudgeGrade::Excellent => out.w2 = out.w2.saturating_add(1),
        JudgeGrade::Great => out.w3 = out.w3.saturating_add(1),
        JudgeGrade::Decent => out.w4 = out.w4.saturating_add(1),
        JudgeGrade::WayOff => out.w5 = out.w5.saturating_add(1),
        JudgeGrade::Miss => out.miss = out.miss.saturating_add(1),
    });

    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn song_clock_separate_float_offsets_match_native_dongo_input() {
        let mut timing = TimingData::from_segments(0.01, -0.008, &TimingSegments {
            bpms: vec![(0.0, 130.0)], ..Default::default()
        }, &[]);
        timing.shift_group_offset_seconds(-0.009);
        // Recorded native input clock and song position from Dongo Bongo.
        // These differ from reconstructing the combined offsets through ns.
        let actual = timing.get_song_position(0.027732426300644875).beat;
        assert_eq!(actual.to_bits(), (0.0015869262861087918_f32).to_bits());
        let mut cache = SongPositionCache::new(&timing);
        assert_eq!(timing.get_song_position_cached(0.027732426300644875, &mut cache).beat.to_bits(), actual.to_bits());
        let _ = timing.get_song_position_cached(1.0, &mut cache);
        assert_eq!(timing.get_song_position_cached(0.027732426300644875, &mut cache).beat.to_bits(), actual.to_bits());
    }


    #[test]
    fn measure_index_rounds_native_signature_boundaries() {
        let timing = TimingData::from_segments(0.0, 0.0, &TimingSegments {
            bpms: vec![(0.0, 120.0)],
            time_signatures: vec![TimeSignatureSegment { beat: 0.0, numerator: 4, denominator: 4 },
                TimeSignatureSegment { beat: 6.0, numerator: 3, denominator: 4 },
                TimeSignatureSegment { beat: 12.0, numerator: 5, denominator: 8 }],
            ..Default::default()
        }, &[]);
        for (beat, expected) in [(0.0,0), (3.0,0), (4.0,1), (5.0,1), (6.0,2),
            (8.0,2), (9.0,3), (12.0,4), (14.0,4), (14.5,5), (17.0,6)] {
            assert_eq!(timing.measure_index_at_beat(beat), expected, "beat {beat}");
        }
        assert_eq!(timing.clone().measure_index_at_beat(14.5), 5);
    }


    use super::*;

    #[test]
    fn capped_max_bpm_preserves_invalid_maps_and_cap_rules() {
        for bpms in [
            vec![],
            vec![(0.0, -0.0), (4.0, 0.0)],
            vec![(0.0, -120.0)],
            vec![(0.0, f32::NAN), (4.0, f32::INFINITY)],
            vec![(8.0, 120.0), (0.0, 240.0), (4.0, f32::NEG_INFINITY)],
        ] {
            let valid = bpms.iter().any(|&(_, bpm)| bpm == 240.0);
            let empty = bpms.is_empty();
            let timing = TimingData::from_segments(
                0.0,
                0.0,
                &TimingSegments {
                    bpms,
                    ..TimingSegments::default()
                },
                &[],
            );
            let expected = if valid {
                [240.0, 240.0, 240.0, 240.0, 240.0, 1.0, 180.0]
            } else if empty {
                [60.0, 60.0, 60.0, 60.0, 60.0, 1.0, 60.0]
            } else {
                [60.0; 7]
            };
            for (cap, expected) in [
                None,
                Some(-1.0),
                Some(0.0),
                Some(f32::NAN),
                Some(f32::INFINITY),
                Some(1.0),
                Some(180.0),
            ]
            .into_iter()
            .zip(expected)
            {
                assert_eq!(timing.get_capped_max_bpm(cap), expected);
            }
        }
        assert_eq!(TimingData::default().get_capped_max_bpm(None), 60.0);
    }

    #[test]
    fn displayed_speed_matches_native() {
        // Exact native Actor values, captured by harness 0.1.51 with
        // ITGmania 5c737928. See tests/fixtures/itgmania-actors/displayed-speed.json.
        {
            // seconds-and-beats
            let timing = TimingData::from_segments(
                0.125,
                0.0,
                &TimingSegments {
                    bpms: vec![(0.0, 120.0)],
                    speeds: vec![
                        SpeedSegment {
                            beat: 0.0,
                            ratio: 0.5,
                            delay: 2.0,
                            unit: SpeedUnit::Seconds,
                        },
                        SpeedSegment {
                            beat: 4.0,
                            ratio: 2.0,
                            delay: 4.0,
                            unit: SpeedUnit::Beats,
                        },
                        SpeedSegment {
                            beat: 8.0,
                            ratio: 0.800000011920929,
                            delay: 0.0,
                            unit: SpeedUnit::Beats,
                        },
                    ],
                    ..TimingSegments::default()
                },
                &[],
            );
            for (beat, music, native_bits) in [
                (-4.0, -1.0, 0x3f800000),
                (-4.0, 0.0, 0x3f800000),
                (0.0, 0.0, 0x3f800000),
                (0.0, 0.125, 0x3f800000),
                (1.0, 0.375, 0x3f700000),
                (2.0, 1.125, 0x3f400000),
                (3.999000072479248, 2.121999979019165, 0x3efed916),
                (4.0, 2.125, 0x3f000000),
                (4.0, 2.130000114440918, 0x3f00f5c4),
                (5.0, 2.625, 0x3f600000),
                (6.0, 3.125, 0x3fa00000),
                (7.0, 3.625, 0x3fd00000),
                (7.999000072479248, 4.119999885559082, 0x3f4cccd2),
                (8.0, 4.125, 0x3f4ccccc),
                (8.00100040435791, 4.125999927520752, 0x3f4ccccd),
            ] {
                let value = ((beat + 1.0) - beat) * timing.get_speed_multiplier(beat, music);
                assert_eq!(value.to_bits(), native_bits, "beat {beat}, music {music}");
            }
        }
        {
            // delay-and-stop
            let timing = TimingData::from_segments(
                0.125,
                0.0,
                &TimingSegments {
                    bpms: vec![(0.0, 120.0)],
                    speeds: vec![
                        SpeedSegment {
                            beat: 0.0,
                            ratio: 0.5,
                            delay: 2.0,
                            unit: SpeedUnit::Seconds,
                        },
                        SpeedSegment {
                            beat: 4.0,
                            ratio: 2.0,
                            delay: 4.0,
                            unit: SpeedUnit::Beats,
                        },
                        SpeedSegment {
                            beat: 8.0,
                            ratio: 0.800000011920929,
                            delay: 0.0,
                            unit: SpeedUnit::Beats,
                        },
                    ],
                    delays: vec![
                        DelaySegment {
                            beat: 4.0,
                            duration: 0.30000001192092896,
                        },
                        DelaySegment {
                            beat: 8.0,
                            duration: 0.4000000059604645,
                        },
                    ],
                    stops: vec![StopSegment {
                        beat: 6.0,
                        duration: 0.5,
                    }],
                    ..TimingSegments::default()
                },
                &[],
            );
            for (beat, music, native_bits) in [
                (3.9800000190734863, 2.119999885559082, 0x3f0051ec),
                (3.989000082015991, 2.119999885559082, 0x3f0051ee),
                (3.990000009536743, 2.119999885559082, 0x3efea0e4),
                (3.999000072479248, 2.119999885559082, 0x3efea0e8),
                (4.0, 2.124000072479248, 0x3effb9ca),
                (4.0, 2.125, 0x3f000000),
                (4.0, 2.2249999046325684, 0x3f0db6da),
                (4.0, 2.424999952316284, 0x3f292492),
                (5.0, 2.924999952316284, 0x3f6db6da),
                (6.0, 3.424999952316284, 0x3f992492),
                (6.0, 3.674999952316284, 0x3faa4924),
                (6.0, 3.924999952316284, 0x3fbb6db6),
                (7.0, 4.425000190734863, 0x3fddb6dc),
                (7.988999843597412, 4.920000076293945, 0x3fffa842),
                (7.989999771118164, 4.920000076293945, 0x3f4ccccc),
                (7.999000072479248, 4.920000076293945, 0x3f4cccd2),
                (8.0, 4.925000190734863, 0x3f4ccccc),
                (8.0, 5.324999809265137, 0x3f4ccccd),
            ] {
                let value = ((beat + 1.0) - beat) * timing.get_speed_multiplier(beat, music);
                assert_eq!(value.to_bits(), native_bits, "beat {beat}, music {music}");
            }
        }
        {
            // first-beat-ramp
            let timing = TimingData::from_segments(
                2.1029999256134033,
                0.0,
                &TimingSegments {
                    bpms: vec![(0.0, 146.0)],
                    speeds: vec![
                        SpeedSegment {
                            beat: 0.0,
                            ratio: 0.30000001192092896,
                            delay: 4.0,
                            unit: SpeedUnit::Beats,
                        },
                        SpeedSegment {
                            beat: 4.0,
                            ratio: 0.8999999761581421,
                            delay: 3.0,
                            unit: SpeedUnit::Seconds,
                        },
                        SpeedSegment {
                            beat: 12.0,
                            ratio: 1.100000023841858,
                            delay: 0.0,
                            unit: SpeedUnit::Beats,
                        },
                    ],
                    delays: vec![DelaySegment {
                        beat: 4.0,
                        duration: 0.25,
                    }],
                    ..TimingSegments::default()
                },
                &[],
            );
            for (beat, music, native_bits) in [
                (-4.0, -1.0, 0x3f800000),
                (-1.0, 2.0, 0x3f800000),
                (0.0, 2.1029999256134033, 0x3f800000),
                (0.5, 2.200000047683716, 0x3f756cfa),
                (1.0, 2.5, 0x3f54b8c1),
                (2.0, 2.924999952316284, 0x3f26641a),
                (3.0, 3.3359999656677246, 0x3ef32c50),
                (3.990000009536743, 3.740000009536743, 0x3e98e668),
                (4.0, 3.746835708618164, 0x3e99999c),
                (4.0, 3.871835708618164, 0x3ea66668),
                (4.0, 3.996835708618164, 0x3eb33335),
                (6.0, 5.0, 0x3f0cf647),
                (10.0, 6.746835708618164, 0x3f666666),
                (12.0, 7.199999809265137, 0x3f8ccccd),
            ] {
                let value = ((beat + 1.0) - beat) * timing.get_speed_multiplier(beat, music);
                assert_eq!(value.to_bits(), native_bits, "beat {beat}, music {music}");
            }
        }
    }

    #[test]
    fn speed_float_queries_preserve_empty_tables_and_extreme_times() {
        for timing in [
            TimingData::default(),
            TimingData::from_segments(0.125, -0.25, &TimingSegments::default(), &[]),
        ] {
            for beat in [-4.0, 0.0, 4.0, f32::NAN, f32::INFINITY] {
                for time in [-0.0, 0.0, 1.0, f32::MIN, f32::MAX, f32::NAN, f32::INFINITY] {
                    assert_eq!(
                        timing.get_speed_multiplier(beat, time).to_bits(),
                        1.0f32.to_bits()
                    );
                }
            }
        }
        let timing = TimingData::from_segments(
            0.125,
            -0.25,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                speeds: vec![SpeedSegment {
                    beat: 0.0,
                    ratio: 0.5,
                    delay: 2.0,
                    unit: SpeedUnit::Seconds,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        for beat in [-4.0, 0.0, 4.0, f32::NAN, f32::INFINITY] {
            for (time, native) in [
                (-0.0, 1.0),
                (0.0, 1.0),
                (1.0, 0.84375),
                (f32::MIN, 1.0),
                (f32::MAX, 0.5),
                (f32::NAN, 0.0),
                (f32::INFINITY, 0.0),
            ] {
                // Native first-segment ramps use music time even before its
                // beat. Invalid inputs retain the prior integer fallback.
                let expected = if beat.is_finite() && time.is_finite() {
                    native
                } else {
                    timing.get_speed_multiplier_ns(beat, timing_ns_from_seconds(time))
                };
                assert_eq!(
                    timing.get_speed_multiplier(beat, time).to_bits(),
                    expected.to_bits()
                );
            }
        }
        assert_eq!(timing.get_speed_multiplier_ns(-4.0, 1_000_000_000), 1.0);
    }

    #[test]
    fn speed_float_ramp_matches_native_before_start() {
        // Exact native TimingData value captured by harness 0.1.74 at beat 4
        // and music time -10. See speed-extrapolation-native.json provenance.
        // DeadSync's constructor takes beat-zero time, the inverse of OFFSET.
        let timing = TimingData::from_segments(
            -0.115,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0), (4.0, 180.0)],
                speeds: vec![
                    SpeedSegment {
                        beat: 2.0,
                        ratio: 0.5,
                        delay: 0.5,
                        unit: SpeedUnit::Seconds,
                    },
                    SpeedSegment {
                        beat: 4.0,
                        ratio: 2.0,
                        delay: 0.5,
                        unit: SpeedUnit::Seconds,
                    },
                ],
                ..Default::default()
            },
            &[],
        );
        assert_eq!(timing.get_speed_multiplier(4.0, -10.0).to_bits(), 3255606968);
        assert_eq!(timing.get_speed_multiplier_ns(4.0, -10_000_000_000), 0.5);
    }

    #[test]
    fn unsorted_bpms_preserve_stable_ties_offsets_and_source_data() {
        for ordered in [
            vec![(0.0, 60.0), (4.0, 180.0), (4.0, 240.0), (8.0, 120.0)],
            vec![(-4.0, 150.0), (-0.0, 60.0), (0.0, 120.0), (4.0, 100.0)],
            vec![(2.0, 180.0), (2.0, 90.0), (8.0, 150.0)],
            vec![
                (0.0, f32::NAN),
                (4.0, f32::INFINITY),
                (4.0, 0.0),
                (8.0, -120.0),
            ],
        ] {
            let canonical = TimingSegments {
                bpms: ordered.clone(),
                ..TimingSegments::default()
            };
            let mut unsorted = canonical.clone();
            unsorted.bpms.rotate_right(1);
            let original = unsorted.bpms.clone();
            let mut actual = TimingData::from_segments(0.125, -0.25, &unsorted, &[]);
            let mut expected = TimingData::from_segments(0.125, -0.25, &canonical, &[]);
            assert_eq!(
                actual
                    .bpms
                    .iter()
                    .map(|p| (p.beat.to_bits(), p.bpm.to_bits()))
                    .collect::<Vec<_>>(),
                ordered
                    .iter()
                    .map(|&(beat, bpm)| (beat.to_bits(), bpm.to_bits()))
                    .collect::<Vec<_>>()
            );
            assert_eq!(actual.max_bpm.to_bits(), expected.max_bpm.to_bits());
            for shift in [0.0, 0.375] {
                actual.shift_song_offset_seconds(shift);
                expected.shift_song_offset_seconds(shift);
                for beat in [-8.0, -0.0, 0.0, 1.0, 2.0, 4.0, 6.0, 8.0, 12.0] {
                    assert_eq!(
                        actual.get_time_for_beat_ns(beat),
                        expected.get_time_for_beat_ns(beat)
                    );
                    assert_eq!(
                        actual.get_time_for_beat_exact(beat).to_bits(),
                        expected.get_time_for_beat_exact(beat).to_bits()
                    );
                    assert_eq!(
                        actual.get_bpm_for_beat(beat).to_bits(),
                        expected.get_bpm_for_beat(beat).to_bits()
                    );
                }
                for time in [-2.0, 0.0, 0.5, 2.0, 4.0, 10.0] {
                    assert_eq!(
                        actual.get_beat_for_time(time).to_bits(),
                        expected.get_beat_for_time(time).to_bits()
                    );
                }
            }
            assert_eq!(
                unsorted
                    .bpms
                    .iter()
                    .map(|&(beat, bpm)| (beat.to_bits(), bpm.to_bits()))
                    .collect::<Vec<_>>(),
                original
                    .iter()
                    .map(|&(beat, bpm)| (beat.to_bits(), bpm.to_bits()))
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn timing_tables_preserve_empty_and_stable_ordering() {
        let empty = sorted_timing_table::<(f32, u8)>(&[], |_| panic!("empty table"));
        assert!(empty.is_empty());
        for values in [
            vec![],
            vec![(0.0, 0)],
            vec![(0.0, 0), (1.0, 1), (1.0, 2)],
            vec![(2.0, 0), (1.0, 1), (1.0, 2), (-1.0, 3)],
        ] {
            let mut expected = values.clone();
            expected.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            let table = sorted_timing_table(&values, |value| value.0);
            assert_eq!(&*table, expected);
            assert_eq!(&*table.clone(), expected);
        }
        let timing = TimingData::from_segments(0.0, 0.0, &TimingSegments::default(), &[]);
        assert!(timing.stops.is_empty());
        assert!(timing.delays.is_empty());
        assert!(timing.warps.is_empty());
        assert!(timing.speeds.is_empty());
        assert!(timing.scrolls.is_empty());
        assert!(timing.fakes.is_empty());
        assert_eq!(timing.get_beat_for_row(0), None);
        assert_eq!(timing.get_beat_for_row(usize::MAX), None);
        assert_eq!(timing.get_row_for_beat(4.0), None);
        assert_eq!(timing.get_time_for_beat(4.0), 4.0);
        assert_eq!(timing.get_displayed_beat(4.0), 4.0);
        assert_eq!(timing.get_speed_multiplier_ns(4.0, 4_000_000_000), 1.0);
    }

    #[test]
    fn bpm_lookup_preserves_boundaries_duplicates_and_nonfinite_queries() {
        let queries = [
            f32::NEG_INFINITY,
            -8.0,
            0.0,
            0.5,
            4.0,
            8.0,
            64.0,
            f32::INFINITY,
            f32::NAN,
        ];
        for beat in queries {
            assert_eq!(TimingData::default().get_bpm_for_beat(beat), 60.0);
        }
        for bpms in [
            vec![],
            vec![(0.0, 120.0)],
            vec![(4.0, 180.0)],
            vec![(0.0, 120.0), (4.0, 180.0), (4.0, 90.0), (8.0, 150.0)],
            vec![(8.0, 150.0), (4.0, 90.0), (0.0, 120.0)],
        ] {
            let timing = TimingData::from_segments(
                0.0,
                0.0,
                &TimingSegments {
                    bpms,
                    ..Default::default()
                },
                &[],
            );
            for beat in queries {
                let index = timing
                    .bpms
                    .binary_search_by(|point| {
                        point.beat.partial_cmp(&beat).unwrap_or(Ordering::Less)
                    })
                    .unwrap_or_else(|index| index.saturating_sub(1));
                assert_eq!(
                    timing.get_bpm_for_beat(beat).to_bits(),
                    timing.bpms[index].bpm.to_bits()
                );
            }
        }
    }

    #[inline(always)]
    fn test_note(row_index: usize, column: usize, grade: JudgeGrade, time_error_ms: f32) -> Note {
        let window = match grade {
            JudgeGrade::Fantastic => Some(TimingWindow::W1),
            JudgeGrade::Excellent => Some(TimingWindow::W2),
            JudgeGrade::Great => Some(TimingWindow::W3),
            JudgeGrade::Decent => Some(TimingWindow::W4),
            JudgeGrade::WayOff => Some(TimingWindow::W5),
            JudgeGrade::Miss => None,
        };
        Note {
            participant: None,
            beat: row_index as f32,
            quantization_idx: 0,
            column,
            note_type: NoteType::Tap,
            row_index,
            result: Some(Judgment {
                time_error_ms,
                time_error_music_ns: judgment::judgment_time_error_music_ns_from_ms(
                    time_error_ms,
                    1.0,
                ),
                grade,
                window,
                miss_because_held: false,
            }),
            early_result: None,
            hold: None,
            mine_result: None,
            is_fake: false,
            can_be_judged: true,
        }
    }

    fn speed_segment(beat: f32, ratio: f32, delay: f32) -> SpeedSegment {
        SpeedSegment {
            beat,
            ratio,
            delay,
            unit: SpeedUnit::Beats,
        }
    }

    fn timing_with_speeds(speeds: Vec<SpeedSegment>) -> TimingData {
        TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                speeds,
                ..TimingSegments::default()
            },
            &[],
        )
    }

    #[test]
    fn timing_rows_are_owned_and_shared_without_changing_searches() {
        let mut rows = vec![-1.0, 0.0, 0.5, 2.0, 8.0];
        let timing = TimingData::from_segments(0.0, 0.0, &TimingSegments::default(), &rows);
        let cloned = timing.clone();
        rows.fill(99.0);
        assert!(Arc::ptr_eq(&timing.row_to_beat, &cloned.row_to_beat));
        for (index, beat) in [-1.0, 0.0, 0.5, 2.0, 8.0].into_iter().enumerate() {
            assert_eq!(cloned.get_beat_for_row(index), Some(beat));
        }
        assert_eq!(cloned.get_beat_for_row(5), None);
        for (beat, row) in [
            (-2.0, 0),
            (-1.0, 0),
            (0.25, 1),
            (0.375, 2),
            (1.25, 2),
            (1.5, 3),
            (5.0, 3),
            (9.0, 4),
            (f32::NEG_INFINITY, 0),
            (f32::INFINITY, 4),
            (f32::NAN, 4),
        ] {
            assert_eq!(cloned.get_row_for_beat(beat), Some(row));
        }
        for cutoff in [-49, -48, -1, 0, 1, 24, 25, 96, 97, 385] {
            let expected = [-48, 0, 24, 96, 384].partition_point(|&row| row < cutoff);
            assert_eq!(cloned.cutoff_row_for_note_row(cutoff), expected);
        }
        for rows in [&[][..], &[3.0][..]] {
            let timing = TimingData::from_segments(0.0, 0.0, &TimingSegments::default(), rows);
            assert_eq!(
                timing.get_row_for_beat(0.0),
                (!rows.is_empty()).then_some(0)
            );
            assert_eq!(timing.get_beat_for_row(0), rows.first().copied());
        }
    }

    #[test]
    fn cutoff_lookup_preserves_even_ties_nan_and_saturation() {
        let cutoffs = [
            i32::MIN,
            -8_388_609,
            -8_388_608,
            -8_388_607,
            -2,
            -1,
            0,
            1,
            2,
            23,
            24,
            8_388_607,
            8_388_608,
            8_388_609,
            i32::MAX,
        ];
        let mut beats = vec![f32::NEG_INFINITY, -0.0, f32::NAN, f32::INFINITY];
        for cutoff in cutoffs {
            let tie = ((f64::from(cutoff) - 0.5) / f64::from(ROWS_PER_BEAT)) as f32;
            beats.extend([tie.next_down(), tie, tie.next_up()]);
        }
        beats.sort_by_key(|&beat| beat_to_note_row(beat));
        let timing = TimingData::from_segments(0.0, 0.0, &TimingSegments::default(), &beats);
        for cutoff in cutoffs {
            let expected = beats.partition_point(|&beat| beat_to_note_row(beat) < cutoff);
            assert_eq!(
                timing.cutoff_row_for_note_row(cutoff),
                expected,
                "row {cutoff}"
            );
        }
    }

    #[test]
    fn speed_runtime_covers_every_segment_after_clones_and_offsets() {
        for count in [0, 1, 2, 32] {
            let speeds = (0..count)
                .map(|i| SpeedSegment {
                    beat: (i / 2) as f32 * 4.0,
                    ratio: [0.5, 2.0, 0.0][i % 3],
                    delay: [-1.0, 0.0, 2.0][i % 3],
                    unit: if i % 2 == 0 {
                        SpeedUnit::Beats
                    } else {
                        SpeedUnit::Seconds
                    },
                })
                .collect();
            let timing = timing_with_speeds(speeds);
            let mut shifted = timing.clone();
            for offset in [-0.125, 0.0, 0.25] {
                shifted.set_global_offset_seconds(offset);
                shifted.shift_song_offset_seconds(offset);
                assert_eq!(shifted.speed_runtime.len(), shifted.speeds.len());
                for beat in [
                    -1.0,
                    0.0,
                    4.0,
                    16.0,
                    64.0,
                    f32::NEG_INFINITY,
                    f32::NAN,
                    f32::INFINITY,
                ] {
                    let time = shifted.get_time_for_beat_ns(beat);
                    for time in [time.saturating_sub(1), time, time.saturating_add(1)] {
                        assert!(shifted.get_speed_multiplier_ns(beat, time).is_finite());
                    }
                }
            }
            assert_eq!(timing.speed_runtime.len(), timing.speeds.len());
        }
    }

    #[test]
    fn timing_clones_share_sorted_timeline_tables() {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                stops: vec![
                    StopSegment {
                        beat: 8.0,
                        duration: 0.2,
                    },
                    StopSegment {
                        beat: 4.0,
                        duration: 0.1,
                    },
                ],
                delays: vec![DelaySegment {
                    beat: 12.0,
                    duration: 0.1,
                }],
                warps: vec![WarpSegment {
                    beat: 16.0,
                    length: 1.0,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        let cloned = timing.clone();

        assert_eq!(
            timing
                .stops
                .iter()
                .map(|segment| segment.beat)
                .collect::<Vec<_>>(),
            [4.0, 8.0]
        );
        assert!(Arc::ptr_eq(&timing.stops, &cloned.stops));
        assert!(Arc::ptr_eq(&timing.delays, &cloned.delays));
        assert!(Arc::ptr_eq(&timing.warps, &cloned.warps));
    }

    #[test]
    fn timing_clones_share_sorted_modifier_tables() {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                speeds: vec![speed_segment(20.0, 1.5, 1.0)],
                scrolls: vec![ScrollSegment {
                    beat: 24.0,
                    ratio: 0.5,
                }],
                fakes: vec![FakeSegment {
                    beat: 28.0,
                    length: 1.0,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        let cloned = timing.clone();

        assert!(Arc::ptr_eq(&timing.speeds, &cloned.speeds));
        assert!(Arc::ptr_eq(&timing.scrolls, &cloned.scrolls));
        assert!(Arc::ptr_eq(&timing.fakes, &cloned.fakes));
    }

    #[test]
    fn offset_mutation_rebuilds_only_time_dependent_shared_tables() {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                speeds: vec![speed_segment(0.0, 1.5, 1.0), speed_segment(8.0, 0.75, 2.0)],
                scrolls: vec![
                    ScrollSegment {
                        beat: 0.0,
                        ratio: 1.0,
                    },
                    ScrollSegment {
                        beat: 8.0,
                        ratio: 0.5,
                    },
                ],
                ..TimingSegments::default()
            },
            &[],
        );
        let mut shifted = timing.clone();

        assert!(Arc::ptr_eq(&timing.speed_runtime, &shifted.speed_runtime));
        assert!(Arc::ptr_eq(&timing.scroll_prefix, &shifted.scroll_prefix));
        shifted.set_global_offset_seconds(0.125);
        assert!(!Arc::ptr_eq(&timing.speed_runtime, &shifted.speed_runtime));
        assert!(Arc::ptr_eq(&timing.scroll_prefix, &shifted.scroll_prefix));
        assert!(Arc::ptr_eq(&timing.speeds, &shifted.speeds));
        assert_eq!(
            timing.get_displayed_beat(12.0),
            shifted.get_displayed_beat(12.0)
        );
    }

    #[test]
    fn combo_multipliers_select_the_active_canonical_row() {
        let segments = [
            ComboSegment {
                beat: 0.0,
                combo: 1,
                miss_combo: 1,
            },
            ComboSegment {
                beat: 4.0,
                combo: 3,
                miss_combo: 2,
            },
        ];

        assert_eq!(combo_multipliers_at_beat(&segments, 3.98), (1, 1));
        assert_eq!(combo_multipliers_at_beat(&segments, 4.0), (3, 2));
        assert_eq!(combo_multipliers_at_beat(&segments, 8.0), (3, 2));
        assert_eq!(combo_multipliers_at_beat(&[], 8.0), (1, 1));
    }

    fn timing_with_scrolls(scrolls: Vec<ScrollSegment>) -> TimingData {
        TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                scrolls,
                ..TimingSegments::default()
            },
            &[],
        )
    }

    fn assert_histogram_eq(actual: &HistogramMs, expected: &HistogramMs) {
        assert_eq!(actual.bins, expected.bins);
        assert_eq!(actual.max_count, expected.max_count);
        assert_eq!(
            actual.worst_observed_ms.to_bits(),
            expected.worst_observed_ms.to_bits()
        );
        assert_eq!(
            actual.worst_window_ms.to_bits(),
            expected.worst_window_ms.to_bits()
        );
        assert_eq!(actual.smoothed.len(), expected.smoothed.len());
        for (&(actual_bin, actual_value), &(expected_bin, expected_value)) in
            actual.smoothed.iter().zip(&expected.smoothed)
        {
            assert_eq!(actual_bin, expected_bin);
            assert_eq!(actual_value.to_bits(), expected_value.to_bits());
        }
    }

    fn summary_notes(rows: usize) -> Vec<Note> {
        let mut notes = Vec::with_capacity(rows + rows / 4);
        for row in 0..rows {
            let error = (row.wrapping_mul(37) % 361) as f32 - 180.25;
            let grade = if row.is_multiple_of(97) {
                JudgeGrade::Miss
            } else {
                [
                    JudgeGrade::Fantastic,
                    JudgeGrade::Excellent,
                    JudgeGrade::Great,
                    JudgeGrade::Decent,
                    JudgeGrade::WayOff,
                ][row % 5]
            };
            notes.push(test_note(row, row % 4, grade, error));
            if row.is_multiple_of(4) {
                notes.push(test_note(row, (row + 1) % 4, grade, error * 0.5));
            }
        }
        notes
    }

    #[test]
    fn incremental_timing_stats_match_owned_offset_iteration() {
        let offsets = [-180.25, -45.0, f32::NAN, -0.0, 12.5, 179.75, f32::INFINITY];
        let expected = timing_stats_from_offsets(offsets);
        let mut accum = TimingStatsAccum::default();
        for offset in offsets {
            accum.record(offset);
        }
        let actual = accum.finish();

        assert_eq!(actual.mean_abs_ms.to_bits(), expected.mean_abs_ms.to_bits());
        assert_eq!(actual.mean_ms.to_bits(), expected.mean_ms.to_bits());
        assert_eq!(actual.stddev_ms.to_bits(), expected.stddev_ms.to_bits());
        assert_eq!(actual.max_abs_ms.to_bits(), expected.max_abs_ms.to_bits());
    }

    #[test]
    fn borrowed_histogram_merge_matches_owned_slice_entrypoint() {
        let notes_a = summary_notes(512);
        let mut notes_b = summary_notes(512);
        notes_b.rotate_left(4);
        notes_b.sort_by_key(|note| note.row_index);
        let histograms = [build_histogram_ms(&notes_a), build_histogram_ms(&notes_b)];
        let expected = merge_histograms_ms(&histograms);
        let actual = merge_histograms_ms_iter(histograms.iter());

        assert_histogram_eq(&actual, &expected);
    }

    #[test]
    fn timing_stats_aggregate_rows() {
        let notes = vec![
            test_note(10, 0, JudgeGrade::Fantastic, -10.0),
            test_note(10, 1, JudgeGrade::Fantastic, 30.0),
            test_note(11, 0, JudgeGrade::Great, -20.0),
        ];

        let stats = compute_note_timing_stats(&notes);
        assert!((stats.mean_ms - 5.0).abs() < 0.0001);
        assert!((stats.mean_abs_ms - 25.0).abs() < 0.0001);
        assert!((stats.max_abs_ms - 30.0).abs() < 0.0001);
        assert!((stats.stddev_ms - 25.0).abs() < 0.0002);
    }

    #[test]
    fn timing_stats_use_last_tap_on_row_instead_of_worst_absolute_offset() {
        let notes = vec![
            test_note(10, 0, JudgeGrade::Decent, -45.0),
            test_note(10, 1, JudgeGrade::Great, 12.0),
            test_note(11, 0, JudgeGrade::Excellent, -6.0),
        ];

        let stats = compute_note_timing_stats(&notes);
        assert!((stats.mean_ms - 3.0).abs() < 0.0001);
        assert!((stats.mean_abs_ms - 9.0).abs() < 0.0001);
        assert!((stats.max_abs_ms - 12.0).abs() < 0.0001);
        assert!((stats.stddev_ms - 9.0).abs() < 0.0002);
    }

    #[test]
    fn timing_stats_skip_miss_rows() {
        let notes = vec![
            test_note(20, 0, JudgeGrade::Miss, 0.0),
            test_note(20, 1, JudgeGrade::Excellent, 15.0),
            test_note(21, 0, JudgeGrade::Great, -10.0),
        ];

        let stats = compute_note_timing_stats(&notes);
        assert!((stats.mean_ms + 10.0).abs() < 0.0001);
        assert!((stats.mean_abs_ms - 10.0).abs() < 0.0001);
        assert!((stats.max_abs_ms - 10.0).abs() < 0.0001);
        assert!(stats.stddev_ms.abs() < 0.0001);
    }

    #[test]
    fn arrow_timing_stats_bucket_per_column_and_skip_misses() {
        let notes = vec![
            test_note(10, 0, JudgeGrade::Fantastic, -4.0),
            test_note(11, 1, JudgeGrade::Excellent, 8.0),
            test_note(12, 2, JudgeGrade::Great, -2.0),
            test_note(13, 3, JudgeGrade::Decent, 16.0),
            // Miss should be excluded from per-column stats even though it
            // still participates in the foot alternation.
            test_note(14, 0, JudgeGrade::Miss, 0.0),
            test_note(15, 0, JudgeGrade::Fantastic, 4.0),
        ];

        let stats = compute_arrow_timing_stats(&notes, 0, 4, None);
        assert_eq!(stats.per_column.len(), 4);
        assert_eq!(stats.per_column[0].count, 2);
        assert!((stats.per_column[0].stats.mean_ms - 0.0).abs() < 0.0001);
        assert!((stats.per_column[0].stats.mean_abs_ms - 4.0).abs() < 0.0001);
        assert!((stats.per_column[0].stats.max_abs_ms - 4.0).abs() < 0.0001);
        assert_eq!(stats.per_column[1].count, 1);
        assert!((stats.per_column[1].stats.mean_ms - 8.0).abs() < 0.0001);
        assert_eq!(stats.per_column[2].count, 1);
        assert_eq!(stats.per_column[3].count, 1);
    }

    #[test]
    fn arrow_timing_stats_attribute_chord_rows_to_alternated_foot() {
        // Row 0: left column forces foot = left.
        // Row 1: chord on up+down -> alternates -> right.
        // Row 2: right column forces foot = right.
        // Row 3: chord on down+up -> alternates -> left.
        let notes = vec![
            test_note(0, 0, JudgeGrade::Fantastic, 1.0),
            test_note(1, 1, JudgeGrade::Fantastic, 2.0),
            test_note(1, 2, JudgeGrade::Fantastic, 2.0),
            test_note(2, 3, JudgeGrade::Fantastic, 3.0),
            test_note(3, 1, JudgeGrade::Fantastic, 4.0),
            test_note(3, 2, JudgeGrade::Fantastic, 4.0),
        ];

        let stats = compute_arrow_timing_stats(&notes, 0, 4, None);
        // Left foot: row 0 (col 0) + chord row 3 contributes both arrows.
        assert_eq!(stats.left_foot.count, 3);
        // Right foot: chord row 1 (both arrows) + row 2 (col 3).
        assert_eq!(stats.right_foot.count, 3);
        // Total per-column count should equal left + right.
        let per_col_total: u32 = stats.per_column.iter().map(|b| b.count).sum();
        assert_eq!(
            per_col_total,
            stats.left_foot.count + stats.right_foot.count
        );
    }

    #[test]
    fn arrow_timing_stats_miss_still_flips_foot() {
        // Miss on col 1 should still alternate the foot (matches scatter plot).
        let notes = vec![
            test_note(0, 0, JudgeGrade::Fantastic, 0.0), // forces left
            test_note(1, 1, JudgeGrade::Miss, 0.0), // alternates -> right (excluded from stats)
            test_note(2, 2, JudgeGrade::Fantastic, 5.0), // alternates -> left
        ];

        let stats = compute_arrow_timing_stats(&notes, 0, 4, None);
        assert_eq!(stats.left_foot.count, 2);
        assert_eq!(stats.right_foot.count, 0);
    }

    #[test]
    fn arrow_timing_stats_use_parity_over_alternation() {
        use std::collections::HashMap;

        let notes = vec![
            test_note(0, 1, JudgeGrade::Fantastic, 2.0),
            test_note(0, 2, JudgeGrade::Fantastic, 2.0),
        ];
        let parity = HashMap::from([((0, 1), ScatterFoot::Left), ((0, 2), ScatterFoot::Right)]);

        let stats = compute_arrow_timing_stats(&notes, 0, 4, Some(&parity));

        assert_eq!(stats.left_foot.count, 1);
        assert_eq!(stats.right_foot.count, 1);
    }

    #[test]
    fn live_timing_stats_keep_recent_64_and_all_samples() {
        let mut stats = LiveTimingStats::default();
        for i in 0..70 {
            let note = test_note(i, 0, JudgeGrade::Fantastic, i as f32 - 35.0);
            record_live_timing_stats(
                &mut stats,
                note.result
                    .as_ref()
                    .expect("test_note always creates a judgment result"),
            );
        }
        let miss = test_note(71, 0, JudgeGrade::Miss, 180.0);
        record_live_timing_stats(
            &mut stats,
            miss.result
                .as_ref()
                .expect("test_note always creates a judgment result"),
        );

        let snapshot = live_timing_stats_snapshot(&stats);
        assert!((snapshot.all.mean_ms + 0.5).abs() < 0.0001);
        assert!((snapshot.all.mean_abs_ms - 17.5).abs() < 0.0001);
        assert!((snapshot.all.max_abs_ms - 35.0).abs() < 0.0001);
        assert!((snapshot.recent.mean_ms - 2.5).abs() < 0.0001);
        assert!((snapshot.recent.mean_abs_ms - 16.09375).abs() < 0.0001);
        assert!((snapshot.recent.max_abs_ms - 34.0).abs() < 0.0001);
    }

    #[test]
    fn histogram_ms_packs_sorted_bins_and_ignores_non_scored_notes() {
        let mut notes = vec![
            test_note(10, 0, JudgeGrade::Fantastic, -10.0),
            test_note(11, 0, JudgeGrade::Fantastic, -10.0),
            test_note(12, 0, JudgeGrade::Excellent, 30.0),
            test_note(13, 0, JudgeGrade::Excellent, 30.0),
            test_note(14, 0, JudgeGrade::Excellent, 30.0),
            test_note(15, 0, JudgeGrade::WayOff, 170.0),
        ];
        notes.push(test_note(16, 0, JudgeGrade::Miss, 0.0));

        let mut mine = test_note(17, 0, JudgeGrade::Fantastic, 12.0);
        mine.note_type = NoteType::Mine;
        notes.push(mine);

        let mut fake = test_note(18, 0, JudgeGrade::Fantastic, 18.0);
        fake.is_fake = true;
        notes.push(fake);

        let hist = build_histogram_ms(&notes);
        assert_eq!(hist.bins, vec![(-10, 2), (30, 3), (170, 1)]);
        assert_eq!(hist.max_count, 3);
        assert!((hist.worst_observed_ms - 170.0).abs() < 0.0001);
        assert!((hist.worst_window_ms - effective_windows_ms()[4]).abs() < 0.0001);
        assert_eq!(
            hist.smoothed.len(),
            ((effective_windows_ms()[4] / HIST_BIN_MS).round() as usize * 2) + 1
        );
    }

    #[test]
    fn histogram_ms_aggregates_rows_like_simply_love_offsets() {
        let notes = vec![
            test_note(10, 0, JudgeGrade::Decent, -45.0),
            test_note(10, 1, JudgeGrade::Great, 12.0),
            test_note(11, 0, JudgeGrade::Excellent, -6.0),
            test_note(12, 0, JudgeGrade::Great, 12.0),
        ];

        let hist = build_histogram_ms(&notes);
        assert_eq!(hist.bins, vec![(-6, 1), (12, 2)]);
        assert_eq!(hist.max_count, 2);
        assert!((hist.worst_observed_ms - 12.0).abs() < 0.0001);
        assert!((hist.worst_window_ms - effective_windows_ms()[2]).abs() < 0.0001);
    }

    #[test]
    fn scatter_points_use_last_tap_offset_for_rows() {
        let notes = vec![
            test_note(10, 0, JudgeGrade::Decent, -45.0),
            test_note(10, 1, JudgeGrade::Great, 12.0),
        ];
        let note_time_cache_ns = vec![1_000_000_000, 1_000_000_000];

        let scatter = build_scatter_points(&notes, &note_time_cache_ns, 0, 4, None);

        assert_eq!(scatter.len(), 1);
        assert_eq!(scatter[0].offset_ms, Some(12.0));
        assert_eq!(scatter[0].row_index, 10);
        assert_eq!(scatter[0].quantization_idx, notes[0].quantization_idx);
    }

    #[test]
    fn histogram_ms_empty_input_still_builds_zero_window_curve() {
        let hist = build_histogram_ms(&[]);
        let expected_window = effective_windows_ms()[hist_window_ix(JudgeGrade::Great)];
        assert!(hist.bins.is_empty());
        assert_eq!(hist.max_count, 0);
        assert_eq!(hist.worst_observed_ms, 0.0);
        assert!((hist.worst_window_ms - expected_window).abs() < 0.0001);
        assert_eq!(
            hist.smoothed.len(),
            ((expected_window / HIST_BIN_MS).round() as usize * 2) + 1
        );
        assert!(hist.smoothed.iter().all(|(_, value)| value.abs() < 0.0001));
    }

    #[test]
    fn zero_histograms_preserve_bins_metadata_and_positive_zero_curve() {
        let mut mine = test_note(1, 0, JudgeGrade::Fantastic, 10.0);
        mine.note_type = NoteType::Mine;
        let mut fake = test_note(2, 0, JudgeGrade::Fantastic, 20.0);
        fake.is_fake = true;
        let ignored = [test_note(0, 0, JudgeGrade::Miss, 170.0), mine, fake];
        let hist = build_histogram_ms(&ignored);
        assert!(hist.bins.is_empty());
        assert_eq!(hist.max_count, 0);
        for (index, &(bin, value)) in hist.smoothed.iter().enumerate() {
            assert_eq!(bin, index as i32 - hist.smoothed.len() as i32 / 2);
            assert_eq!(value.to_bits(), 0.0f32.to_bits());
        }
        for extent in [10, 3000] {
            let source = HistogramMs {
                bins: vec![(-extent, 0), (extent, 0)],
                worst_observed_ms: 80.0,
                worst_window_ms: 90.0,
                ..HistogramMs::default()
            };
            let merged = merge_histograms_ms(&[source]);
            assert_eq!(merged.max_count, 0);
            assert_eq!(merged.worst_observed_ms, 80.0);
            assert_eq!(merged.worst_window_ms, 90.0);
            if extent == 10 {
                assert!(merged.bins.is_empty());
            } else {
                assert_eq!(merged.bins, [(-extent, 0), (extent, 0)]);
            }
            assert_eq!(merged.smoothed.len(), 181);
            assert!(
                merged
                    .smoothed
                    .iter()
                    .all(|&(_, value)| value.to_bits() == 0.0f32.to_bits())
            );
        }
    }

    #[test]
    fn continuous_beats_preserve_timing_discontinuities() {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0), (4.0, 60.0)],
                stops: vec![StopSegment {
                    beat: 4.0,
                    duration: 0.25,
                }],
                delays: vec![DelaySegment {
                    beat: 6.0,
                    duration: 0.125,
                }],
                warps: vec![WarpSegment {
                    beat: 8.0,
                    length: 1.0,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        for (beat, expected) in [
            (-0.01, -0.005),
            (3.999, 1.9995),
            (4.0, 2.0),
            (4.001, 2.251),
            (5.999, 4.249),
            (6.0, 4.375),
            (6.001, 4.376),
            (7.999, 6.374),
            (8.0, 6.375),
            (8.5, 6.375),
            (9.0, 6.375),
            (9.001, 6.376),
        ] {
            let actual = timing.get_time_for_beat_exact(beat);
            assert!(
                (actual - expected).abs() < 0.000_002,
                "beat {beat}: {actual} != {expected}"
            );
        }
        assert_eq!(timing.get_time_for_beat(3.999), 2.0);
        assert!(timing.get_time_for_beat_exact(f32::NAN).is_nan());
    }

    #[test]
    fn beat_time_lookup_ns_round_trips_through_stops_and_delays() {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0), (4.0, 60.0)],
                stops: vec![StopSegment {
                    beat: 4.0,
                    duration: 0.250,
                }],
                delays: vec![DelaySegment {
                    beat: 6.0,
                    duration: 0.125,
                }],
                ..TimingSegments::default()
            },
            &[],
        );

        let beat = 8.0;
        let time_ns = timing.get_time_for_beat_ns(beat);
        let time_sec = timing.get_time_for_beat(beat);

        assert!((timing_ns_to_seconds(time_ns) - time_sec).abs() < 0.000_001);
        assert!((timing.get_beat_for_time_ns(time_ns) - beat).abs() < 0.0001);
    }

    #[test]
    fn beat_time_cache_matches_complex_timing_across_rewinds_and_offsets() {
        let mut timing = TimingData::from_segments(
            0.037,
            -0.011,
            &TimingSegments {
                bpms: vec![(0.0, 120.0), (4.0, 173.0), (9.0, 91.0), (16.0, 240.0)],
                stops: vec![
                    StopSegment {
                        beat: 5.0,
                        duration: 0.125,
                    },
                    StopSegment {
                        beat: 16.0,
                        duration: 0.050,
                    },
                ],
                delays: vec![DelaySegment {
                    beat: 7.0,
                    duration: 0.075,
                }],
                warps: vec![WarpSegment {
                    beat: 10.0,
                    length: 2.0,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        let batches = [
            &[-2.0, 0.0, 1.0, 4.0, 5.0, 5.0, 7.0, 10.0, 10.5, 12.0, 18.0][..],
            &[18.0, 2.0, 6.0, 11.0, 3.0, 20.0][..],
        ];

        let mut cache = BeatTimeCache::new(&timing);
        for beats in batches {
            for &beat in beats {
                assert_eq!(
                    timing.get_time_for_beat_ns_cached(beat, &mut cache),
                    timing.get_time_for_beat_ns(beat),
                    "beat {beat}",
                );
            }
        }

        timing.set_global_offset_seconds(0.023);
        timing.shift_song_offset_seconds(-0.041);
        for beat in [0.0, 4.0, 10.5, 12.0, 20.0] {
            assert_eq!(
                timing.get_time_for_beat_ns_cached(beat, &mut cache),
                timing.get_time_for_beat_ns(beat),
                "shifted beat {beat}",
            );
        }
        for beat in [f32::NEG_INFINITY, f32::NAN, f32::INFINITY, f32::MAX] {
            assert_eq!(
                timing.get_time_for_beat_ns_cached(beat, &mut cache),
                timing.get_time_for_beat_ns(beat),
            );
        }
    }

    #[test]
    fn time_for_beat_no_offset_excludes_global_offset() {
        let global_offset = 0.020;
        let timing = TimingData::from_segments(
            0.0,
            global_offset,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                ..TimingSegments::default()
            },
            &[],
        );

        let beat = 8.0;
        let no_offset_ns = timing.get_time_for_beat_no_offset_ns(beat);
        let with_offset_ns = timing.get_time_for_beat_ns(beat);

        // The no-offset time is the internal time; get_time_for_beat_ns subtracts
        // the global offset, so they must differ by exactly that offset.
        let offset_ns = timing_ns_from_seconds(global_offset);
        assert_eq!(no_offset_ns - with_offset_ns, offset_ns);

        // At 120 BPM beat 8 lands at 4.0 s of internal music time.
        assert!((timing_ns_to_seconds(no_offset_ns) - 4.0).abs() < 0.000_001);
    }

    #[test]
    fn calibration_uses_playback_rate_without_changing_audio_origin() {
        for global in [-0.040, 0.0, 0.040] {
            let mut timing = TimingData::from_segments(
                0.125,
                global,
                &TimingSegments {
                    bpms: vec![(0.0, 120.0)],
                    ..Default::default()
                },
                &[],
            );
            timing.shift_group_offset_seconds(-0.009);
            let native = timing.clone();
            let mut beat_cache = BeatTimeCache::new(&timing);
            let mut info_cache = BeatInfoCache::new(&timing);
            let mut song_cache = SongPositionCache::new(&timing);
            for rate in [0.5, 1.0, 1.5, 2.0, 1.0] {
                timing.set_global_offset_seconds_with_rate(global, rate);
                for beat in [-2.0, 0.0, 8.0, 16.0] {
                    let audio_time = native.get_time_for_beat_no_offset_ns(beat);
                    let expected = audio_time - timing_ns_from_seconds(global * rate);
                    assert_eq!(timing.get_time_for_beat_no_offset_ns(beat), audio_time);
                    assert_eq!(
                        timing.get_time_for_beat_no_offset_ns_cached(beat, &mut beat_cache),
                        audio_time,
                    );
                    assert_eq!(timing.get_time_for_beat_ns(beat), expected);
                    assert_eq!(
                        timing.get_time_for_beat_ns_cached(beat, &mut beat_cache),
                        expected,
                    );
                    assert!(
                        (timing
                            .get_beat_info_from_time_ns_cached(expected, &mut info_cache)
                            .beat
                            - beat)
                            .abs()
                            < 0.000_01
                    );
                    let seconds = timing_ns_to_seconds(expected);
                    assert!((timing.get_song_position(seconds).beat - beat).abs() < 0.000_01);
                    assert!(
                        (timing.get_song_position_cached(seconds, &mut song_cache).beat - beat)
                            .abs()
                            < 0.000_01
                    );
                    assert_eq!(
                        timing.get_time_for_beat_exact(beat),
                        timing_ns_to_seconds(expected),
                    );
                    // Explicit native rates operate on the original real-time
                    // offset, irrespective of the configured integer-clock rate.
                    for explicit_rate in [0.5, 1.0, 2.0] {
                        assert_eq!(
                            timing.get_song_time_for_beat(beat, explicit_rate).to_bits(),
                            native.get_song_time_for_beat(beat, explicit_rate).to_bits(),
                        );
                        assert_eq!(
                            timing
                                .get_song_position_with_rate(seconds, explicit_rate)
                                .beat
                                .to_bits(),
                            native
                                .get_song_position_with_rate(seconds, explicit_rate)
                                .beat
                                .to_bits(),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn calibration_offset_updates_keep_rate_and_rebuild_speed_timing() {
        let mut timing = timing_with_speeds(vec![speed_segment(4.0, 2.0, 4.0)]);
        let audio_time = timing.get_time_for_beat_no_offset_ns(6.0);
        timing.set_global_offset_seconds_with_rate(0.125, 2.0);
        for offset in [0.125, -0.250, 0.0, 0.040] {
            timing.set_global_offset_seconds(offset);
            let expected = audio_time - timing_ns_from_seconds(offset * 2.0);
            assert_eq!(timing.get_time_for_beat_no_offset_ns(6.0), audio_time);
            assert_eq!(timing.get_time_for_beat_ns(6.0), expected);
            assert!(
                (timing.get_song_position(timing_ns_to_seconds(expected)).beat - 6.0).abs()
                    < 0.000_01
            );
            assert!(
                (timing.get_speed_multiplier(6.0, timing_ns_to_seconds(expected)) - 1.5).abs()
                    < 0.000_01
            );
            assert!((timing.get_speed_multiplier_ns(6.0, expected) - 1.5).abs() < 0.000_01);
        }
        for rate in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            timing.set_global_offset_seconds_with_rate(0.040, rate);
            assert_eq!(
                timing.get_time_for_beat_ns(6.0),
                audio_time - timing_ns_from_seconds(0.040),
            );
            assert_eq!(timing.global_offset_rate, 1.0);
        }
        assert_eq!(TimingData::default().global_offset_rate, 1.0);
    }

    #[test]
    fn beat_zero_speed_applies_during_negative_lead_in() {
        let timing = timing_with_speeds(vec![speed_segment(0.0, 0.1, 0.0)]);
        let beat = -12.0;
        let time_ns = timing.get_time_for_beat_ns(beat);

        let speed = timing.get_speed_multiplier_ns(beat, time_ns);

        assert!((speed - 0.1).abs() < 0.0001);
    }

    #[test]
    fn delayed_starting_speed_keeps_default_before_beat_zero() {
        let timing = timing_with_speeds(vec![speed_segment(0.0, 0.1, 4.0)]);
        let beat = -12.0;
        let time_ns = timing.get_time_for_beat_ns(beat);

        let speed = timing.get_speed_multiplier_ns(beat, time_ns);

        assert!((speed - 1.0).abs() < 0.0001);
    }

    #[test]
    fn future_zero_delay_first_speed_applies_before_segment() {
        let timing = timing_with_speeds(vec![speed_segment(2.0, 0.1, 0.0)]);
        let beat = -12.0;
        let time_ns = timing.get_time_for_beat_ns(beat);

        let lead_in_speed = timing.get_speed_multiplier_ns(beat, time_ns);
        let segment_speed = timing.get_speed_multiplier_ns(2.0, timing.get_time_for_beat_ns(2.0));

        assert!((lead_in_speed - 0.1).abs() < 0.0001);
        assert!((segment_speed - 0.1).abs() < 0.0001);
    }

    #[test]
    fn speed_transition_interpolation_stays_unchanged() {
        let timing = timing_with_speeds(vec![
            speed_segment(0.0, 0.5, 0.0),
            speed_segment(4.0, 2.0, 4.0),
        ]);

        let speed = timing.get_speed_multiplier_ns(6.0, timing.get_time_for_beat_ns(6.0));

        assert!((speed - 1.25).abs() < 0.0001);
    }

    #[test]
    fn starting_zero_scroll_holds_negative_lead_in_displayed_beat() {
        let timing = timing_with_scrolls(vec![
            ScrollSegment {
                beat: 0.0,
                ratio: 0.0,
            },
            ScrollSegment {
                beat: 4.0,
                ratio: 1.0,
            },
        ]);

        assert!((timing.get_displayed_beat(-12.0) - 0.0).abs() < 0.0001);
        assert!((timing.get_displayed_beat(-1.0) - 0.0).abs() < 0.0001);
        assert!((timing.get_displayed_beat(2.0) - 0.0).abs() < 0.0001);
        assert!((timing.get_displayed_beat(5.0) - 1.0).abs() < 0.0001);
    }

    #[test]
    fn displayed_scroll_matches_native_rounding() {
        // Native TimingData 5c737928: Edgar SCROLLS, note 160, recorded
        // ArrowEffects offsets at six 60 Hz frames. FMA shifts these by 1/512px.
        let timing = timing_with_scrolls(
            [
                (0.0, 3.3),
                (80.0, 1.0),
                (96.0, 0.7),
                (112.0, 0.35),
                (124.0, 0.7),
                (126.0, 1.0),
                (152.0, 0.3),
                (159.0, 0.7),
                (160.0, 0.35),
            ]
            .map(|(beat, ratio)| ScrollSegment { beat, ratio })
            .to_vec(),
        );
        let mut cache = DisplayedBeatCache::new();
        for (beat, offset) in [
            (123.41056060791016_f32, 1946.005859375_f32),
            (153.05667114257812, 158.9140625),
            (155.69277954101562, 108.30078125),
            (156.05776977539062, 101.29296875),
            (163.27667236328125, -73.3984375),
            (168.18389892578125, -183.3203125),
        ] {
            for displayed in [
                timing.get_displayed_beat(beat),
                timing.get_displayed_beat_cached(beat, &mut cache),
            ] {
                assert_eq!(
                    ((timing.get_displayed_beat(160.0) - displayed) * 64.0).to_bits(),
                    offset.to_bits(),
                    "native scroll offset at beat {beat}",
                );
            }
        }
    }

    #[test]
    fn displayed_beat_cache_matches_scroll_queries_and_rewinds() {
        let timing = timing_with_scrolls(vec![
            ScrollSegment {
                beat: 0.0,
                ratio: 0.0,
            },
            ScrollSegment {
                beat: 4.0,
                ratio: -0.5,
            },
            ScrollSegment {
                beat: 8.0,
                ratio: 1.75,
            },
            ScrollSegment {
                beat: 16.0,
                ratio: 0.25,
            },
        ]);
        let mut cache = DisplayedBeatCache::new();
        for beat in [
            -12.0,
            0.0,
            3.5,
            4.0,
            7.0,
            8.0,
            20.0,
            20.0,
            2.0,
            9.0,
            -1.0,
            17.0,
            f32::NAN,
            f32::INFINITY,
        ] {
            assert_eq!(
                timing.get_displayed_beat_cached(beat, &mut cache).to_bits(),
                timing.get_displayed_beat(beat).to_bits(),
                "beat {beat}",
            );
        }
    }

    #[test]
    fn beat_info_cache_uses_ns_timing_for_freezes_and_delays() {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                stops: vec![StopSegment {
                    beat: 4.0,
                    duration: 0.250,
                }],
                delays: vec![DelaySegment {
                    beat: 6.0,
                    duration: 0.125,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        let mut cache = BeatInfoCache::new(&timing);

        let stop_midpoint = timing
            .get_time_for_beat_ns(4.0)
            .saturating_add(timing_ns_from_seconds(0.100));
        let stop_info = timing.get_beat_info_from_time_ns_cached(stop_midpoint, &mut cache);
        assert!(stop_info.is_in_freeze);
        assert!(!stop_info.is_in_delay);
        assert!((stop_info.beat - 4.0).abs() < 0.0001);

        let delay_midpoint = timing
            .get_time_for_beat_ns(6.0)
            .saturating_sub(timing_ns_from_seconds(0.050));
        let delay_info = timing.get_beat_info_from_time_ns_cached(delay_midpoint, &mut cache);
        assert!(!delay_info.is_in_freeze);
        assert!(delay_info.is_in_delay);
        assert!((delay_info.beat - 6.0).abs() < 0.0001);
    }

    #[test]
    fn beat_info_carries_the_exact_active_bpm_through_timing_events() {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 123.45), (4.0, 177.7), (8.0, 91.3), (10.5, 205.25)],
                stops: vec![StopSegment {
                    beat: 6.0,
                    duration: 0.250,
                }],
                delays: vec![DelaySegment {
                    beat: 4.0,
                    duration: 0.125,
                }],
                warps: vec![WarpSegment {
                    beat: 10.0,
                    length: 1.0,
                }],
                ..TimingSegments::default()
            },
            &[],
        );
        let start = timing
            .get_time_for_beat_ns(-1.0)
            .saturating_sub(timing_ns_from_seconds(0.050));
        let end = timing
            .get_time_for_beat_ns(14.0)
            .saturating_add(timing_ns_from_seconds(0.050));
        let mut cache = BeatInfoCache::new(&timing);
        let mut time_ns = start;

        while time_ns <= end {
            let uncached = timing.get_beat_info_from_time_ns(time_ns);
            let cached = timing.get_beat_info_from_time_ns_cached(time_ns, &mut cache);
            let expected_bpm = timing.get_bpm_for_beat(uncached.beat);

            assert_eq!(uncached.bpm.to_bits(), expected_bpm.to_bits());
            assert_eq!(cached.beat.to_bits(), uncached.beat.to_bits());
            assert_eq!(cached.bpm.to_bits(), uncached.bpm.to_bits());
            assert_eq!(cached.is_in_freeze, uncached.is_in_freeze);
            assert_eq!(cached.is_in_delay, uncached.is_in_delay);

            time_ns = time_ns.saturating_add(7_000_000);
        }

        for beat in [0.0, 4.0, 6.0, 8.0, 10.0, 11.0, 14.0] {
            let info = timing.get_beat_info_from_time_ns(timing.get_time_for_beat_ns(beat));
            assert_eq!(
                info.bpm.to_bits(),
                timing.get_bpm_for_beat(info.beat).to_bits(),
            );
        }
    }

    #[test]
    fn warp_start_row_with_stop_remains_judgable() {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 100.0)],
                stops: vec![StopSegment {
                    beat: 60.0,
                    duration: 0.150,
                }],
                warps: vec![WarpSegment {
                    beat: 60.0,
                    length: 0.250,
                }],
                ..TimingSegments::default()
            },
            &[],
        );

        assert!(timing.is_judgable_at_beat(60.0));
        assert!(!timing.is_warp_at_beat(60.0));
        assert!(timing.is_warp_at_beat(60.125));
        assert!(!timing.is_judgable_at_beat(60.125));
    }

    #[test]
    fn beat_zero_delay_precedes_a_chain_of_warps() {
        let segments = TimingSegments {
            bpms: vec![(0.0, 110.0)],
            delays: [(0.0, 0.545455), (8.0, 0.272727), (16.0, 0.136364)]
                .into_iter()
                .map(|(beat, duration)| DelaySegment { beat, duration })
                .collect(),
            warps: [0.0, 8.0, 16.0]
                .into_iter()
                .map(|beat| WarpSegment { beat, length: 8.0 })
                .collect(),
            ..TimingSegments::default()
        };
        let timing = TimingData::from_segments(0.0, 0.0, &segments, &[]);
        let mut info_cache = BeatInfoCache::new(&timing);
        for (seconds, beat) in [(0.0, 0.0), (0.54, 0.0), (0.55, 8.0), (0.82, 16.0), (0.1, 0.0)] {
            let info = timing.get_beat_info_from_time(seconds);
            assert_eq!(info.beat, beat, "music time {seconds}s");
            assert!(info.is_in_delay, "music time {seconds}s");
            let cached = timing.get_beat_info_from_time_cached(seconds, &mut info_cache);
            assert_eq!(cached.beat, beat, "cached music time {seconds}s");
            assert!(cached.is_in_delay, "cached music time {seconds}s");
        }

        let mut beat_cache = BeatTimeCache::new(&timing);
        for (beat, seconds) in [
            (0.0, 0.545455),
            (8.0, 0.818182),
            (8.375, 0.818182),
            (24.0, 0.954546),
        ] {
            let time = timing.get_time_for_beat_ns(beat);
            assert!(
                (timing_ns_to_seconds(time) - seconds).abs() < 0.000001,
                "beat {beat}"
            );
            assert_eq!(
                timing.get_time_for_beat_ns_cached(beat, &mut beat_cache),
                time
            );
        }
    }

    #[test]
    fn warp_start_row_with_delay_remains_judgable() {
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 100.0)],
                delays: vec![DelaySegment {
                    beat: 14.0,
                    duration: 0.150,
                }],
                warps: vec![WarpSegment {
                    beat: 14.0,
                    length: 0.250,
                }],
                ..TimingSegments::default()
            },
            &[],
        );

        assert!(timing.is_judgable_at_beat(14.0));
        assert!(!timing.is_warp_at_beat(14.0));
        assert!(timing.is_warp_at_beat(14.125));
        assert!(!timing.is_judgable_at_beat(14.125));
    }

    #[test]
    fn disabled_top_windows_demote_perfect_hits_to_greats() {
        let profile = TimingProfile::default_itg_with_fa_plus();
        let disabled = [true, true, false, false, false];
        let profile_ns = TimingProfileNs::from_profile_scaled(&profile, 1.0);

        let judged = classify_offset_ns_with_disabled_windows(0, &profile_ns, &disabled)
            .expect("great window should still accept perfect offsets");

        assert_eq!(judged, (JudgeGrade::Great, TimingWindow::W3));
    }

    #[test]
    fn disabled_bottom_windows_turn_outer_w4_hits_into_misses() {
        let profile = TimingProfile::default_itg_with_fa_plus();
        let disabled = [false, false, false, true, true];
        let profile_ns = TimingProfileNs::from_profile_scaled(&profile, 1.0);
        let offset_ns = i64::midpoint(profile_ns.windows_ns[2], profile_ns.windows_ns[3]);

        assert!(
            classify_offset_ns_with_disabled_windows(offset_ns, &profile_ns, &disabled).is_none()
        );
    }

    #[test]
    fn ns_largest_enabled_window_tracks_disabled_way_offs() {
        let profile = TimingProfile::default_itg_with_fa_plus();
        let disabled = [false, false, false, false, true];
        let profile_ns = TimingProfileNs::from_profile_scaled(&profile, 1.0);

        let largest = largest_enabled_tap_window_ns(&profile_ns, &disabled)
            .expect("great or better stays on");

        assert_eq!(largest, profile_ns.windows_ns[3]);
    }

    #[test]
    fn ns_classifier_handles_window_edges() {
        let profile = TimingProfile::default_itg_with_fa_plus();
        let disabled = [false; 5];
        let profile_ns = TimingProfileNs::from_profile_scaled(&profile, 1.5);
        let w0 = profile_ns
            .fa_plus_window_ns
            .expect("default profile has W0");
        let w = profile_ns.windows_ns;
        let cases = [
            (0, Some((JudgeGrade::Fantastic, TimingWindow::W0))),
            (1, Some((JudgeGrade::Fantastic, TimingWindow::W0))),
            (w0, Some((JudgeGrade::Fantastic, TimingWindow::W0))),
            (w0 + 1, Some((JudgeGrade::Fantastic, TimingWindow::W1))),
            (w[0], Some((JudgeGrade::Fantastic, TimingWindow::W1))),
            (w[0] + 1, Some((JudgeGrade::Excellent, TimingWindow::W2))),
            (w[1], Some((JudgeGrade::Excellent, TimingWindow::W2))),
            (w[1] + 1, Some((JudgeGrade::Great, TimingWindow::W3))),
            (w[2], Some((JudgeGrade::Great, TimingWindow::W3))),
            (w[2] + 1, Some((JudgeGrade::Decent, TimingWindow::W4))),
            (w[3], Some((JudgeGrade::Decent, TimingWindow::W4))),
            (w[3] + 1, Some((JudgeGrade::WayOff, TimingWindow::W5))),
            (w[4], Some((JudgeGrade::WayOff, TimingWindow::W5))),
            (w[4] + 1, None),
        ];

        for (offset_ns, expected) in cases {
            for signed_offset_ns in [offset_ns, -offset_ns] {
                assert_eq!(
                    classify_offset_ns_with_disabled_windows(
                        signed_offset_ns,
                        &profile_ns,
                        &disabled
                    ),
                    expected,
                    "offset_ns={signed_offset_ns}",
                );
            }
        }
    }

    #[test]
    fn song_clock_group_shift_preserves_integer_timing() {
        let mut original=TimingData::from_segments(0.532426,-0.008,&TimingSegments {
            bpms:vec![(0.0,71.697998),(2.0,74.014),(14.0,73.051003)],
            ..Default::default()
        },&[]);
        let mut separate=original.clone();
        original.shift_song_offset_seconds(-0.009);
        separate.shift_group_offset_seconds(-0.009);
        for global in [-0.008,0.125] {
            original.set_global_offset_seconds(global);
            separate.set_global_offset_seconds(global);
            for beat in [-4.0,0.0,0.01,17.25,20.5,44.75] {
                assert_eq!(original.get_time_for_beat_ns(beat),separate.get_time_for_beat_ns(beat));
                assert_eq!(original.get_time_for_beat_exact(beat).to_bits(),separate.get_time_for_beat_exact(beat).to_bits());
            }
        }
    }
}

#[cfg(test)]
#[path = "timing_lookup_perf.rs"]
mod lookup_perf;
