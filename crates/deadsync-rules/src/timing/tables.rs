//! Song-lifetime timing tables and the prepared event walk.
//!
//! Every table of a song lives in one shared allocation. Alongside the authored
//! segments it holds the native event walk from the start of the song: one step
//! per BPM change, stop, delay, warp and warp end, in the order ITGmania visits
//! them. Lookups search or resume those steps instead of merging four tables
//! and rounding their beats to rows again on every query.

use super::{
    ScrollPrefix, SpeedSegment, TimeSignatureSegment, TimingNs, TimingSegments, bpm_at_beat,
    timing_ns_from_seconds,
};
use deadsync_core::timing::{ROWS_PER_BEAT, beat_to_note_row, note_row_to_beat};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::mem::{MaybeUninit, align_of, size_of};
use std::sync::Arc;

/// Times below this magnitude can be added and subtracted without reaching the
/// saturation that the direct walk applies at the ends of i64.
const TIME_LIMIT: u64 = 1 << 61;
/// Row differences and doubled rows stay inside i32 below this magnitude.
const ROW_LIMIT: u32 = 1 << 29;
/// Event rows below this magnitude are exact in f32, and so are their
/// differences. Their beats still resolve half a row.
const EVENT_ROW_LIMIT: f32 = (1 << 22) as f32;

#[inline(always)]
pub(super) const fn times_in_range(a: TimingNs, b: TimingNs) -> bool {
    a.unsigned_abs() | b.unsigned_abs() < TIME_LIMIT
}

#[inline(always)]
pub(super) const fn row_in_range(row: i32) -> bool {
    row.unsigned_abs() < ROW_LIMIT
}

#[derive(Clone, Copy)]
#[repr(u32)]
enum StepKind {
    Origin,
    WarpDest,
    Bpm,
    Delay,
    Stop,
    Warp,
    End,
}

/// The state of the event walk after one event.
///
/// The first step is the origin and the last one is an end marker, so a reader
/// between them always has a current and a next step.
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct TimingStep {
    /// Time after the event and its pause, relative to the origin.
    pub leave_ns: TimingNs,
    /// Native float seconds from the previous event. Zero inside a warp.
    pub span: f32,
    /// Seconds of a stop or delay, otherwise zero.
    pub pause: f32,
    /// Twice the row, plus one for a stop or warp. A beat marker is visited
    /// after BPM changes, delays and warp ends on its row but before those.
    pub key: i32,
    pub bpm: f32,
    pub bps: f32,
    /// Kind in the low three bits, then whether the walk is warping, then the
    /// index of a pause in its own table.
    tag: u32,
}

const KIND: u32 = 7;
const WARPING: u32 = 1 << 3;
const INDEX_SHIFT: u32 = 4;

impl TimingStep {
    #[inline(always)]
    const fn is(&self, kind: StepKind) -> bool {
        self.tag & KIND == kind as u32
    }

    #[inline(always)]
    pub const fn row(&self) -> i32 {
        self.key >> 1
    }

    #[inline(always)]
    pub fn beat(&self) -> f32 {
        note_row_to_beat(self.row())
    }

    #[inline(always)]
    pub const fn is_warping(&self) -> bool {
        self.tag & WARPING != 0
    }

    #[inline(always)]
    pub const fn is_end(&self) -> bool {
        self.is(StepKind::End)
    }

    #[inline(always)]
    pub const fn is_delay(&self) -> bool {
        self.is(StepKind::Delay)
    }

    #[inline(always)]
    pub const fn is_pause(&self) -> bool {
        self.is_delay() || self.is(StepKind::Stop)
    }

    #[inline(always)]
    pub const fn pause_index(&self) -> usize {
        (self.tag >> INDEX_SHIFT) as usize
    }

    /// Time at which the walk reaches this event, before its pause.
    #[inline(always)]
    pub fn arrive_ns(&self) -> TimingNs {
        self.leave_ns - timing_ns_from_seconds(self.pause)
    }

    /// Native float seconds from this event over `beats` that hold no event.
    #[inline(always)]
    pub fn seconds_over(&self, beats: f32) -> f32 {
        if self.is_warping() {
            0.0
        } else {
            beats / self.bps
        }
    }
}

/// The last step visited before a beat marker: the largest key it may have.
#[inline(always)]
pub(super) const fn marker_key(row: i32) -> i32 {
    row * 2
}

/// The last step that `visited` accepts. Accepted steps form a prefix.
#[inline(always)]
pub(super) fn find_step(steps: &[TimingStep], visited: impl Fn(&TimingStep) -> bool) -> usize {
    // The origin is always visited and the end marker never is.
    match steps {
        [_, events @ .., _] => events.partition_point(visited),
        _ => 0,
    }
}

/// Advances a cursor over the steps that `visited` accepts.
///
/// A cursor that does not fit these steps is positioned by a search.
#[inline(always)]
pub(super) fn advance_step(
    steps: &[TimingStep],
    from: usize,
    visited: impl Fn(&TimingStep) -> bool,
) -> usize {
    let mut index = from;
    if index.saturating_add(1) >= steps.len() {
        return find_step(steps, visited);
    }
    while let Some(next) = steps.get(index + 1)
        && !next.is_end()
        && visited(next)
    {
        index += 1;
    }
    index
}

/// Retreats a valid cursor over nearby steps that `visited` no longer accepts,
/// falling back to binary search for longer backward jumps.
#[inline(always)]
pub(super) fn retreat_step(
    steps: &[TimingStep],
    from: usize,
    visited: impl Fn(&TimingStep) -> bool,
) -> usize {
    if from.saturating_add(1) >= steps.len() {
        return find_step(steps, visited);
    }
    let mut index = from;
    for _ in 0..8 {
        if index == 0 || visited(&steps[index]) {
            return index;
        }
        index -= 1;
    }
    find_step(steps, visited)
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct BpmPoint {
    pub beat: f32,
    pub bpm: f32,
}

/// A stop, delay, warp or fake with its beat already rounded to a row.
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct RowSegment {
    pub beat: f32,
    /// Seconds for stops and delays, beats for warps and fakes.
    pub length: f32,
    pub row: i32,
}

impl RowSegment {
    /// Clears `on_event_rows` for a beat that steps cannot hold.
    #[inline(always)]
    fn new(beat: f32, length: f32, on_event_rows: &mut bool) -> Self {
        let row = if is_event_beat(beat) {
            row_index(raised_row(beat))
        } else {
            *on_event_rows = false;
            beat_to_note_row(beat)
        };
        Self { beat, length, row }
    }
}

/// Whether a beat is on a row that steps can hold. NaN is not.
#[inline(always)]
fn is_event_beat(beat: f32) -> bool {
    (beat * ROWS_PER_BEAT as f32).abs() < EVENT_ROW_LIMIT
}

/// Adding this to an f32 below [`EVENT_ROW_LIMIT`] leaves no fraction bits, so
/// the sum is rounded to an integer with ties to even, like `beat_to_note_row`.
const RAISE: f32 = (3 << 22) as f32;

/// The row of a beat that passed [`is_event_beat`], plus [`RAISE`]. Raised rows
/// compare and subtract like rows, and their bits count up with them.
#[inline(always)]
fn raised_row(beat: f32) -> f32 {
    beat * ROWS_PER_BEAT as f32 + RAISE
}

/// A raised row as a row.
#[inline(always)]
fn row_index(raised: f32) -> i32 {
    debug_assert!((raised - RAISE).abs() <= EVENT_ROW_LIMIT);
    raised.to_bits() as i32 - RAISE.to_bits() as i32
}

/// `note_row_to_beat` for differences of event rows. A quotient by 48 is never
/// near enough to the middle of two f32 values for the f64 error to change its
/// rounding, and a product leaves the divider free.
#[inline(always)]
fn event_beats(rows: f32) -> f32 {
    (f64::from(rows) * (1.0 / ROWS_PER_BEAT as f64)) as f32
}

/// A table's place in the shared allocation: its first word and its length.
#[derive(Clone, Copy, Default)]
struct TableRange {
    start: u32,
    len: u32,
}

#[derive(Clone, Default)]
pub(super) struct TimingTables {
    words: Arc<[MaybeUninit<u64>]>,
    steps: TableRange,
    bpms: TableRange,
    stops: TableRange,
    delays: TableRange,
    warps: TableRange,
    fakes: TableRange,
    speeds: TableRange,
    scroll_prefix: TableRange,
    time_signatures: TableRange,
    row_to_beat: TableRange,
}

macro_rules! tables {
    ($($name:ident: $item:ty),+ $(,)?) => {
        impl TimingTables {
            $(
                #[inline(always)]
                pub fn $name(&self) -> &[$item] {
                    // SAFETY: only `build` sets a nonempty range, after it
                    // wrote that many values of this type there.
                    unsafe { self.table(self.$name.start, self.$name.len) }
                }
            )+
        }
    };
}

tables! {
    steps: TimingStep,
    bpms: BpmPoint,
    stops: RowSegment,
    delays: RowSegment,
    warps: RowSegment,
    fakes: RowSegment,
    speeds: SpeedSegment,
    scroll_prefix: ScrollPrefix,
    time_signatures: TimeSignatureSegment,
    row_to_beat: f32,
}

/// Properties of the authored tables that later queries depend on.
#[derive(Clone, Copy)]
pub(super) struct TableFacts {
    /// A cursor that resumes the direct walk recovers the BPM that a walk from
    /// the start has. Off-row and duplicate BPM changes can make it differ, and
    /// cursors on such maps keep the direct walk.
    pub resumable: bool,
    /// Without either, every row can be judged.
    pub has_warps_or_fakes: bool,
    pub pause_rows_sorted: [bool; 2],
    pub scroll_prefix_sorted: bool,
    pub bpms_strictly_sorted: bool,
    pub monotonic_row_times: bool,
    pub max_bpm: f32,
}

impl Default for TableFacts {
    fn default() -> Self {
        Self {
            resumable: false,
            has_warps_or_fakes: false,
            pause_rows_sorted: [false; 2],
            scroll_prefix_sorted: false,
            bpms_strictly_sorted: false,
            monotonic_row_times: true,
            max_bpm: 0.0,
        }
    }
}

/// Hands out consecutive parts of an allocation sized for all tables.
struct TableWriter<'a> {
    rest: &'a mut [MaybeUninit<u32>],
    at: usize,
}

impl<'a> TableWriter<'a> {
    /// Writes to the part of the allocation behind its first `used` slots.
    fn new(rest: &'a mut [MaybeUninit<u64>], used: usize) -> Self {
        // The end of the allocation, and so every place and length in it,
        // fits the ranges.
        assert!(
            used + rest.len() <= u32::MAX as usize / 2,
            "timing tables exceed 16 GiB"
        );
        Self {
            // SAFETY: a u64 slot is two u32 slots, and both may be uninitialized.
            rest: unsafe {
                std::slice::from_raw_parts_mut(rest.as_mut_ptr().cast(), rest.len() * 2)
            },
            at: used * 2,
        }
    }

    fn take<T: Copy + 'a>(&mut self, len: usize) -> (TableRange, &'a mut [MaybeUninit<T>]) {
        const { assert!(size_of::<T>().is_multiple_of(4) && align_of::<T>() <= 4) };
        if len == 0 {
            return (TableRange::default(), &mut []);
        }
        let words = len * (size_of::<T>() / 4);
        let (part, rest) = std::mem::take(&mut self.rest).split_at_mut(words);
        let range = TableRange {
            start: self.at as u32,
            len: len as u32,
        };
        self.rest = rest;
        self.at += words;
        // SAFETY: `part` is exclusive, aligned for `T`, exactly `len` values
        // long, and MaybeUninit accepts any contents.
        let part = unsafe { std::slice::from_raw_parts_mut(part.as_mut_ptr().cast(), len) };
        (range, part)
    }

    fn copy<T: Copy + 'a>(&mut self, values: &[T]) -> TableRange {
        let (range, part) = self.take(values.len());
        part.write_copy_of_slice(values);
        range
    }

    fn put<T: Copy + 'a>(
        &mut self,
        items: impl ExactSizeIterator<Item = T>,
    ) -> (TableRange, &'a [T]) {
        let (range, part) = self.take(items.len());
        let mut written = 0;
        for (slot, item) in part.iter_mut().zip(items) {
            slot.write(item);
            written += 1;
        }
        assert_eq!(written, part.len(), "timing table ended early");
        // SAFETY: the loop above wrote every value.
        (range, unsafe { part.assume_init_ref() })
    }
}

/// Orders a table by beat. Authored tables are nearly always in order already.
pub(super) fn sorted_by_beat<T: Copy>(values: &[T], beat: impl Fn(&T) -> f32) -> Cow<'_, [T]> {
    if values
        .windows(2)
        .all(|pair| beat(&pair[0]) <= beat(&pair[1]))
    {
        return Cow::Borrowed(values);
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| beat(a).partial_cmp(&beat(b)).unwrap_or(Ordering::Less));
    Cow::Owned(sorted)
}

/// What one pass over the BPM changes finds out about them.
struct BpmScan {
    strictly_sorted: bool,
    /// Steps can hold every change.
    usable: bool,
    /// A cursor finds its BPM from the beat of its last row. That is the BPM
    /// it left with if every change is at or before the beat of its own row,
    /// and after the beat of the row before.
    resumable: bool,
    /// Only for usable changes.
    max_bpm: f32,
}

/// Compares every change without branches, so that several share a vector.
fn scan_bpms(bpms: &[(f32, f32)]) -> BpmScan {
    // The bits of positive BPMs count up with them. Those of negative ones are
    // below, and those of positive NaNs above infinity.
    const MIN_BPM: i32 = StepWriter::MIN_BPM.to_bits() as i32;
    const INFINITY: i32 = f32::INFINITY.to_bits() as i32;
    let usable =
        |&(beat, bpm): &(f32, f32)| is_event_beat(beat) & (bpm.to_bits() as i32 >= MIN_BPM);
    let on_time = |beat: f32| beat <= (raised_row(beat) - RAISE) / ROWS_PER_BEAT as f32;
    let mut scan = BpmScan {
        strictly_sorted: true,
        usable: bpms.first().is_some_and(usable),
        resumable: bpms.first().is_some_and(|first| on_time(first.0)),
        max_bpm: 0.0,
    };
    let mut max_bpm = bpms.first().map_or(0, |first| first.1.to_bits() as i32);
    for (before, change) in bpms.iter().zip(bpms.get(1..).unwrap_or_default()) {
        scan.strictly_sorted &= before.0 < change.0;
        scan.usable &= usable(change);
        // A beat that rounds to a later row is more than a third of a row past
        // the row before it, and rounding the beat of that row moves it less.
        scan.resumable &= on_time(change.0) & (raised_row(before.0) < raised_row(change.0));
        max_bpm = max_bpm.max(change.1.to_bits() as i32);
    }
    scan.usable &= max_bpm < INFINITY;
    scan.max_bpm = f32::from_bits(max_bpm as u32);
    scan
}

/// Whether song times cannot decrease from one row to the next. Tables with
/// steps already passed these checks.
#[cold]
fn row_times_are_monotonic(
    bpms: &[BpmPoint],
    pauses: [&[RowSegment]; 2],
    warps: &[RowSegment],
) -> bool {
    // Leave room for the signed row differences in the timing walk.
    let usable_row =
        |beat: f32, row: i32| beat.is_finite() && row.unsigned_abs() <= i32::MAX as u32 / 2;
    warps.is_empty()
        && bpms.iter().all(|point| {
            usable_row(point.beat, beat_to_note_row(point.beat))
                && point.bpm.is_finite()
                && point.bpm / 60.0 > 0.0
        })
        && pauses.into_iter().flatten().all(|pause| {
            usable_row(pause.beat, pause.row) && pause.length.is_finite() && pause.length >= 0.0
        })
}

impl TimingTables {
    /// # Safety
    ///
    /// `len` must be zero, or `start` the first of that many values of type `T`
    /// that were written to the allocation.
    #[inline(always)]
    unsafe fn table<T: Copy>(&self, start: u32, len: u32) -> &[T] {
        // SAFETY: the caller vouches for the contents. An empty range starts at
        // zero, where the pointer is aligned for every table and never read.
        unsafe {
            let first = self.words.as_ptr().cast::<u32>().add(start as usize);
            std::slice::from_raw_parts(first.cast(), len as usize)
        }
    }

    pub fn build(segments: &TimingSegments, row_to_beat: &[f32]) -> (Self, TableFacts) {
        let bpms: &[(f32, f32)] = if segments.bpms.is_empty() {
            &[(0.0, 60.0)]
        } else {
            &segments.bpms
        };
        let mut bpm_scan = scan_bpms(bpms);
        let mut bpms = Cow::Borrowed(bpms);
        if !bpm_scan.strictly_sorted
            && let Cow::Owned(sorted) = sorted_by_beat(&bpms, |point| point.0)
        {
            bpm_scan = scan_bpms(&sorted);
            bpms = Cow::Owned(sorted);
        }
        let stops = sorted_by_beat(&segments.stops, |segment| segment.beat);
        let delays = sorted_by_beat(&segments.delays, |segment| segment.beat);
        let warps = sorted_by_beat(&segments.warps, |segment| segment.beat);
        let fakes = sorted_by_beat(&segments.fakes, |segment| segment.beat);
        let speeds = sorted_by_beat(&segments.speeds, |segment| segment.beat);
        let scrolls = sorted_by_beat(&segments.scrolls, |segment| segment.beat);
        let time_signatures = sorted_by_beat(&segments.time_signatures, |segment| segment.beat);

        // Each warp adds at most one end. The origin and end markers add two.
        let max_steps = bpms.len() + stops.len() + delays.len() + 2 * warps.len() + 2;
        let step_words = max_steps * (size_of::<TimingStep>() / 8);
        let row_segments = stops.len() + delays.len() + warps.len() + fakes.len();
        let table_bytes = bpms.len() * size_of::<BpmPoint>()
            + row_segments * size_of::<RowSegment>()
            + size_of_val(&*speeds)
            + scrolls.len() * size_of::<ScrollPrefix>()
            + size_of_val(&*time_signatures)
            + size_of_val(row_to_beat);
        let mut words = Arc::new_uninit_slice(step_words + table_bytes.div_ceil(8));
        let (steps, tables) = Arc::get_mut(&mut words)
            .expect("new timing tables have one owner")
            .split_at_mut(step_words);
        // SAFETY: the step area is exclusive, aligned for u64, holds exactly
        // `max_steps` steps, and MaybeUninit accepts any contents.
        let steps = unsafe {
            std::slice::from_raw_parts_mut(
                steps.as_mut_ptr().cast::<MaybeUninit<TimingStep>>(),
                max_steps,
            )
        };
        let mut writer = TableWriter::new(tables, step_words);

        let (bpm_range, bpm_points) =
            writer.put(bpms.iter().map(|&(beat, bpm)| BpmPoint { beat, bpm }));
        let mut on_event_rows = true;
        let (stop_range, stop_rows) = writer.put(
            stops
                .iter()
                .map(|stop| RowSegment::new(stop.beat, stop.duration, &mut on_event_rows)),
        );
        let (delay_range, delay_rows) = writer.put(
            delays
                .iter()
                .map(|delay| RowSegment::new(delay.beat, delay.duration, &mut on_event_rows)),
        );
        let (warp_range, warp_rows) = writer.put(
            warps
                .iter()
                .map(|warp| RowSegment::new(warp.beat, warp.length, &mut on_event_rows)),
        );
        let (fake_range, _) = writer.put(
            fakes
                .iter()
                .map(|fake| RowSegment::new(fake.beat, fake.length, &mut true)),
        );
        let speed_range = writer.copy(&speeds);
        let mut cum_displayed = 0.0_f32;
        let mut last_beat = 0.0_f32;
        let mut last_ratio = 1.0_f32;
        let (scroll_range, scroll_prefix) = writer.put(scrolls.iter().map(|scroll| {
            // TimingData::GetDisplayedBeat rounds the product before adding.
            cum_displayed += (scroll.beat - last_beat) * last_ratio;
            last_beat = scroll.beat;
            last_ratio = scroll.ratio;
            ScrollPrefix {
                beat: scroll.beat,
                cum_displayed,
                ratio: scroll.ratio,
            }
        }));
        let signature_range = writer.copy(&time_signatures);
        let row_range = writer.copy(row_to_beat);

        let source = StepSource {
            bpms: bpm_points,
            stops: stop_rows,
            delays: delay_rows,
            warps: warp_rows,
        };
        let steps = if bpm_scan.usable && on_event_rows {
            write_steps(steps, &source, &bpm_scan)
        } else {
            None
        };
        let walk = steps.unwrap_or_else(|| WalkFacts {
            steps: 0,
            resumable: false,
            monotonic_row_times: row_times_are_monotonic(
                bpm_points,
                [stop_rows, delay_rows],
                warp_rows,
            ),
            max_bpm: bpm_points
                .iter()
                .map(|point| point.bpm)
                .filter(|bpm| bpm.is_finite())
                .fold(0.0, |max, bpm| if bpm > max { bpm } else { max }),
        });
        // Sorting orders beats other than NaN, and row rounding with its
        // saturating cast is monotonic, including infinities. NaNs can break
        // that order, so those tables retain the scan. Steps have none.
        let rows_sorted = |rows: &[RowSegment]| {
            rows.len() > 8 && (walk.steps != 0 || rows.iter().all(|segment| !segment.beat.is_nan()))
        };
        let facts = TableFacts {
            resumable: walk.resumable,
            has_warps_or_fakes: !warps.is_empty() || !fakes.is_empty(),
            pause_rows_sorted: [rows_sorted(stop_rows), rows_sorted(delay_rows)],
            scroll_prefix_sorted: scroll_prefix
                .windows(2)
                .all(|pair| pair[0].beat <= pair[1].beat),
            bpms_strictly_sorted: bpm_scan.strictly_sorted,
            monotonic_row_times: walk.monotonic_row_times,
            max_bpm: walk.max_bpm,
        };
        let tables = Self {
            words,
            steps: TableRange {
                start: 0,
                len: walk.steps,
            },
            bpms: bpm_range,
            stops: stop_range,
            delays: delay_range,
            warps: warp_range,
            fakes: fake_range,
            speeds: speed_range,
            scroll_prefix: scroll_range,
            time_signatures: signature_range,
            row_to_beat: row_range,
        };
        (tables, facts)
    }

    /// Whether two handles read the same allocation.
    #[cfg(test)]
    pub fn shares_storage(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.words, &other.words)
    }

    /// The same tables for queries that must walk directly.
    #[cfg(test)]
    pub fn without_steps(&self) -> Self {
        Self {
            steps: TableRange::default(),
            ..self.clone()
        }
    }

    /// A BPM table in any order, without the checks and steps of a real map.
    #[cfg(test)]
    pub fn from_raw_bpms(points: &[BpmPoint]) -> Self {
        let mut words = Arc::new_uninit_slice(points.len());
        let slots = Arc::get_mut(&mut words).expect("new timing tables have one owner");
        let mut writer = TableWriter::new(slots, 0);
        let bpms = writer.copy(points);
        Self {
            words,
            bpms,
            ..Self::default()
        }
    }
}

struct StepSource<'a> {
    bpms: &'a [BpmPoint],
    stops: &'a [RowSegment],
    delays: &'a [RowSegment],
    warps: &'a [RowSegment],
}

/// What recording the steps found out about a map.
struct WalkFacts {
    steps: u32,
    resumable: bool,
    monotonic_row_times: bool,
    max_bpm: f32,
}

/// The first BPM change and stop that are not recorded yet.
struct NextEvents {
    bpm: usize,
    stop: usize,
}

/// The state of the native event walk while its steps are recorded.
struct StepWriter<'a> {
    slots: std::slice::IterMut<'a, MaybeUninit<TimingStep>>,
    leave_ns: TimingNs,
    /// Raised, like all rows here.
    row: f32,
    bpm: f32,
    bps: f32,
    warping: u32,
    /// Every stop and delay has to be shorter than this many seconds.
    pause_limit: f32,
}

impl StepWriter<'_> {
    /// The slowest BPM in steps. All event rows together then take less than
    /// 2^59 nanoseconds.
    const MIN_BPM: f32 = 0.01;
    /// All pauses in steps together take less than this many seconds, which is
    /// 2^60 nanoseconds.
    const MAX_PAUSE: f32 = (1 << 30) as f32;

    /// Moves to an event on a row that is not before the current one, and
    /// returns the float seconds that takes.
    #[inline(always)]
    fn advance(&mut self, row: f32) -> f32 {
        let span = if self.warping != 0 {
            0.0
        } else {
            event_beats(row - self.row) / self.bps
        };
        self.row = row;
        self.leave_ns += step_ns(span);
        span
    }

    /// Records an event at the current row.
    #[inline(always)]
    fn push(&mut self, kind: StepKind, span: f32, pause: f32, index: usize) -> Option<()> {
        let late = matches!(kind, StepKind::Stop | StepKind::Warp);
        self.slots.next()?.write(TimingStep {
            leave_ns: self.leave_ns,
            span,
            pause,
            key: row_index(self.row) * 2 + i32::from(late),
            bpm: self.bpm,
            bps: self.bps,
            tag: kind as u32 | self.warping | (index as u32) << INDEX_SHIFT,
        });
        Some(())
    }

    #[inline(always)]
    fn push_pause(&mut self, kind: StepKind, row: f32, seconds: f32, index: usize) -> Option<()> {
        // Written so that NaN fails.
        if !(seconds >= 0.0 && seconds < self.pause_limit) {
            return None;
        }
        let span = self.advance(row);
        self.leave_ns += step_ns(seconds);
        self.push(kind, span, seconds, index)
    }

    #[inline(always)]
    fn push_bpm(&mut self, row: f32, bpm: f32) -> Option<()> {
        let span = self.advance(row);
        self.bpm = bpm;
        self.bps = bpm / 60.0;
        self.push(StepKind::Bpm, span, 0.0, 0)
    }

    /// Records the BPM changes up to `last_bpm_row` and the stops up to
    /// `last_stop_row`, which is not a later one, starting at `next`.
    ///
    /// These are nearly all events of any map, and a function of its own keeps
    /// the walk in registers.
    #[inline(never)]
    fn push_bpms_and_stops(
        &mut self,
        (bpms, last_bpm_row): (&[BpmPoint], f32),
        (stops, last_stop_row): (&[RowSegment], f32),
        next: &mut NextEvents,
    ) -> Option<()> {
        let NextEvents { mut bpm, mut stop } = *next;
        let mut walk = StepWriter {
            slots: std::mem::take(&mut self.slots),
            ..*self
        };
        while let Some(pause) = stops.get(stop)
            && let row = raised_row(pause.beat)
            && row <= last_stop_row
        {
            // A BPM change comes before a stop on its row.
            while let Some(point) = bpms.get(bpm)
                && let bpm_row = raised_row(point.beat)
                && bpm_row <= row
            {
                walk.push_bpm(bpm_row, point.bpm)?;
                bpm += 1;
            }
            walk.push_pause(StepKind::Stop, row, pause.length, stop)?;
            stop += 1;
        }
        while let Some(point) = bpms.get(bpm)
            && let row = raised_row(point.beat)
            && row <= last_bpm_row
        {
            walk.push_bpm(row, point.bpm)?;
            bpm += 1;
        }
        *self = walk;
        *next = NextEvents { bpm, stop };
        Some(())
    }
}

/// `timing_ns_from_seconds` for the bounded, positive times in steps.
#[inline(always)]
fn step_ns(seconds: f32) -> TimingNs {
    debug_assert!((0.0..=StepWriter::MAX_PAUSE).contains(&seconds));
    // SAFETY: `StepWriter` bounds spans by its slowest BPM and pauses by its
    // longest one, both far inside the range of i64.
    unsafe { (f64::from(seconds) * 1_000_000_000.0).to_int_unchecked() }
}

/// Records the native event walk from the start of the song.
///
/// Returns `None` for maps with negative stops or BPMs, warps that end before
/// they start, or extreme values. Queries on them keep the direct walk.
fn write_steps(
    out: &mut [MaybeUninit<TimingStep>],
    source: &StepSource<'_>,
    bpm_scan: &BpmScan,
) -> Option<WalkFacts> {
    let &StepSource {
        bpms,
        stops,
        delays,
        warps,
    } = source;
    if out.len() > (u32::MAX >> INDEX_SHIFT) as usize {
        return None;
    }
    // A table without further events never comes first.
    const NEVER: f32 = f32::INFINITY;
    let segment_row = |rows: &[RowSegment], index: usize| {
        rows.get(index)
            .map_or(NEVER, |segment| raised_row(segment.beat))
    };

    let total = out.len();
    let bpm = bpm_at_beat(bpms, 0.0);
    let mut walk = StepWriter {
        slots: out.iter_mut(),
        leave_ns: 0,
        row: RAISE,
        bpm,
        bps: bpm / 60.0,
        warping: 0,
        pause_limit: StepWriter::MAX_PAUSE / (stops.len() + delays.len()) as f32,
    };
    walk.push(StepKind::Origin, 0.0, 0.0, 0)?;

    let (mut delay, mut warp) = (0, 0);
    let mut next_delay = segment_row(delays, 0);
    let mut next_warp = segment_row(warps, 0);
    let mut warp_beat = 0.0_f32;
    let mut warp_end = NEVER;
    let first_segment = first_row(segment_row(stops, 0), first_row(next_delay, next_warp));
    let first_bpm = bpms.first().map_or(NEVER, |point| raised_row(point.beat));
    // Each table is sorted, so rows only go backwards before the first event
    // or in a warp that ends before it starts.
    if first_row(first_bpm, first_segment) < RAISE {
        return None;
    }
    // Before the first change a cursor would search for its BPM.
    let resumable = bpm_scan.resumable && first_bpm <= first_segment;
    let mut next = NextEvents { bpm: 0, stop: 0 };
    loop {
        // On equal rows a warp end comes first, then the BPM change, delay,
        // stop and warp.
        let ends_warp = warp_end <= first_row(next_delay, next_warp);
        let is_delay = next_delay <= next_warp;
        let (last_bpm_row, last_stop_row) = if ends_warp {
            (warp_end - 1.0, warp_end - 1.0)
        } else if is_delay {
            (next_delay, next_delay - 1.0)
        } else {
            (next_warp, next_warp)
        };
        let next_bpm = bpms
            .get(next.bpm)
            .map_or(NEVER, |point| raised_row(point.beat));
        if next_bpm <= last_bpm_row || segment_row(stops, next.stop) <= last_stop_row {
            walk.push_bpms_and_stops((bpms, last_bpm_row), (stops, last_stop_row), &mut next)?;
        }
        if ends_warp {
            if warp_end == NEVER {
                break;
            }
            // A BPM change on this row follows without time passing, so no cursor
            // rests before it.
            let span = walk.advance(warp_end);
            walk.warping = 0;
            walk.push(StepKind::WarpDest, span, 0.0, 0)?;
            warp_end = NEVER;
        } else if is_delay {
            walk.push_pause(StepKind::Delay, next_delay, delays[delay].length, delay)?;
            delay += 1;
            next_delay = segment_row(delays, delay);
        } else {
            let segment = &warps[warp];
            warp_beat = warp_beat.max(segment.beat + segment.length);
            if !is_event_beat(warp_beat) {
                return None;
            }
            warp_end = raised_row(warp_beat);
            if warp_end <= next_warp {
                // The end would come before the start in marker order.
                return None;
            }
            let span = walk.advance(next_warp);
            walk.warping = WARPING;
            walk.push(StepKind::Warp, span, 0.0, 0)?;
            warp += 1;
            next_warp = segment_row(warps, warp);
        }
    }
    let warping = walk.warping;
    walk.slots.next()?.write(TimingStep {
        leave_ns: TimingNs::MAX,
        span: f32::INFINITY,
        pause: 0.0,
        key: i32::MAX,
        bpm: walk.bpm,
        bps: walk.bps,
        tag: StepKind::End as u32 | warping,
    });
    Some(WalkFacts {
        steps: (total - walk.slots.len()) as u32,
        resumable: resumable || bpms.len() <= 1,
        monotonic_row_times: warps.is_empty(),
        max_bpm: bpm_scan.max_bpm,
    })
}

/// The smaller of two rows, neither of which is NaN.
#[inline(always)]
fn first_row(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}
