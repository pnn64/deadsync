use crate::measure_actors::EditMeasureTextSlots;
use crate::measure_actors::{append_beat_bar, append_cue_bar, append_edit_measure_number};
use crate::notes::ScrollTravel;
use deadlib_math::Fma;
use deadlib_present::actors::{Actor, FlatDraw};
use deadsync_core::timing::{beat_to_note_row, note_row_to_beat};
use deadsync_rules::scroll::ScrollSpeedSetting;
use deadsync_rules::timing::{
    BeatTimeCache, DelaySegment, ScrollSegment, StopSegment, TimeSignatureSegment,
    default_time_signature,
};
use deadsync_core::hud_style::NotefieldHudStyle;
use std::ops::Range;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasureLineMode {
    Off,
    Measure,
    Quarter,
    Eighth,
    Edit,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MeasureComposeRequest<'a, 'travel> {
    pub mode: MeasureLineMode,
    pub show_cues: bool,
    pub hud_style: &'a NotefieldHudStyle,
    pub column_xs: &'a [f32],
    pub column_dirs: &'a [f32],
    pub column_receptor_ys: &'a [f32],
    /// Prepared lane-0 Tipsy + MoveY offset, shared by both direction groups.
    pub lane_offset: f32,
    pub num_cols: usize,
    pub spacing_multiplier: f32,
    pub field_zoom: f32,
    pub playfield_center_x: f32,
    pub screen_height: f32,
    pub current_beat: f32,
    pub scroll_speed: ScrollSpeedSetting,
    pub scroll_reference_bpm: f32,
    pub music_rate: f32,
    pub time_signatures: &'a [TimeSignatureSegment],
    pub bpms: &'a [(f32, f32)],
    pub stops: &'a [StopSegment],
    pub delays: &'a [DelaySegment],
    pub scrolls: &'a [ScrollSegment],
    pub displayed_beat_monotonic: bool,
    pub cue_visible_row_range: Option<(i32, i32)>,
    pub edit_measure_text_slot_base: u8,
    pub travel: &'a ScrollTravel<'travel>,
}

#[derive(Clone, Copy, Debug)]
struct MeasureGroup {
    min_x: f32,
    max_x: f32,
    receptor_y: f32,
    direction: f32,
}

impl MeasureGroup {
    #[inline(always)]
    fn y_for_beat(
        self,
        request: &MeasureComposeRequest<'_, '_>,
        beat: f32,
        beat_cache: &mut BeatTimeCache,
    ) -> f32 {
        self.direction.fma(
            request
                .travel
                .adjusted(request.travel.raw_beat_cached(beat, beat_cache)),
            self.receptor_y,
        ) + request.lane_offset
    }
}

#[derive(Clone, Copy, Debug)]
struct MeasureLinePlan {
    edit: bool,
    alpha_measure: f32,
    alpha_quarter: f32,
    alpha_eighth: f32,
    alpha_sixteenth: f32,
    line_step: f32,
    normal_unit_scale: i64,
    edit_candidate_step_rows: i32,
}

/// Four immutable timing slices resolved once for every direction group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CueSegmentRanges {
    pub scrolls: Range<usize>,
    pub bpms: Range<usize>,
    pub delays: Range<usize>,
    pub stops: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditBeatBarInfo {
    pub frame: u32,
    pub measure_index: Option<i64>,
}

const fn valid_sig(sig: TimeSignatureSegment) -> TimeSignatureSegment {
    if sig.numerator > 0 && sig.denominator > 0 {
        sig
    } else {
        default_time_signature()
    }
}

const fn sig_at(segments: &[TimeSignatureSegment], index: usize) -> TimeSignatureSegment {
    if segments.is_empty() {
        default_time_signature()
    } else {
        valid_sig(segments[index])
    }
}

fn sig_count(segments: &[TimeSignatureSegment]) -> usize {
    segments.len().max(1)
}

fn bar_step_rows(sig: TimeSignatureSegment) -> i32 {
    (beat_to_note_row(valid_sig(sig).denominator as f32 / 4.0) / 4).max(1)
}

fn measure_frequency(sig: TimeSignatureSegment) -> i32 {
    valid_sig(sig).numerator.saturating_mul(4).max(1)
}

fn bars_in_segment(start_row: i32, end_row: i32, sig: TimeSignatureSegment) -> i64 {
    if end_row <= start_row {
        return 0;
    }
    EditBeatBarSegmentCache {
        start_row,
        step_rows: bar_step_rows(sig),
        measure_frequency: measure_frequency(sig),
    }
    .bars_before_end_row(end_row)
}

fn measure_index_before(segments: &[TimeSignatureSegment], index: usize) -> i64 {
    if index == 0 {
        return 0;
    }
    let mut total = 0;
    // Adjacent segments share their boundary row and validated signature.
    let mut sig = sig_at(segments, 0);
    let mut start_row = beat_to_note_row(sig.beat);
    for i in 0..index {
        let next_sig = sig_at(segments, i + 1);
        let end_row = beat_to_note_row(next_sig.beat);
        total += bars_in_segment(start_row, end_row, sig);
        sig = next_sig;
        start_row = end_row;
    }
    total
}

/// Stack-only cursor for a monotonic or seeking sequence of edit-bar rows.
#[derive(Clone, Copy)]
struct EditBeatBarSegmentCache {
    start_row: i32,
    step_rows: i32,
    measure_frequency: i32,
}

impl EditBeatBarSegmentCache {
    fn bars_before_end_row(self, end_row: i32) -> i64 {
        if end_row <= self.start_row {
            return 0;
        }
        let rows = i64::from(end_row) - i64::from(self.start_row) - 1;
        // Validated factors are positive, with a product below 2^60.
        let period = i64::from(self.step_rows) * i64::from(self.measure_frequency);
        if rows < period { 1 } else { rows / period + 1 }
    }
}

fn edit_beat_bar_segment_cache(
    segments: &[TimeSignatureSegment],
    index: usize,
) -> EditBeatBarSegmentCache {
    let sig = sig_at(segments, index);
    EditBeatBarSegmentCache {
        start_row: beat_to_note_row(sig.beat),
        step_rows: bar_step_rows(sig),
        measure_frequency: measure_frequency(sig),
    }
}

fn next_edit_beat_bar_start_row(segments: &[TimeSignatureSegment], index: usize) -> i32 {
    segments
        .get(index + 1)
        .map_or(i32::MAX, |sig| beat_to_note_row(sig.beat))
}

#[derive(Clone, Copy)]
pub struct EditBeatBarCursor<'a> {
    segments: &'a [TimeSignatureSegment],
    index: usize,
    measure_index_before: i64,
    segment: EditBeatBarSegmentCache,
    next_start_row: i32,
}

impl<'a> EditBeatBarCursor<'a> {
    #[must_use]
    pub fn new(row: i32, segments: &'a [TimeSignatureSegment]) -> Self {
        let index = sig_index_at_row(segments, row);
        Self {
            segments,
            index,
            measure_index_before: measure_index_before(segments, index),
            segment: edit_beat_bar_segment_cache(segments, index),
            next_start_row: next_edit_beat_bar_start_row(segments, index),
        }
    }

    fn advance_to(&mut self, row: i32) {
        while self.index + 1 < self.segments.len() && row >= self.next_start_row {
            self.measure_index_before += self.segment.bars_before_end_row(self.next_start_row);
            self.index += 1;
            self.segment = edit_beat_bar_segment_cache(self.segments, self.index);
            self.next_start_row = next_edit_beat_bar_start_row(self.segments, self.index);
        }
        while self.index > 0 && row < self.segment.start_row {
            let previous = self.index - 1;
            let previous_segment = edit_beat_bar_segment_cache(self.segments, previous);
            self.measure_index_before -=
                previous_segment.bars_before_end_row(self.segment.start_row);
            self.index = previous;
            self.segment = previous_segment;
            self.next_start_row = next_edit_beat_bar_start_row(self.segments, self.index);
        }
    }

    pub fn info_for_row(&mut self, row: i32) -> Option<EditBeatBarInfo> {
        if row < 0 {
            return None;
        }
        self.advance_to(row);
        edit_beat_bar_info_cached(row, self.segment, self.measure_index_before)
    }
}

fn sig_index_at_row(segments: &[TimeSignatureSegment], row: i32) -> usize {
    if segments.is_empty() {
        return 0;
    }
    segments
        .partition_point(|sig| row >= beat_to_note_row(sig.beat))
        .saturating_sub(1)
}

fn edit_beat_bar_info_cached(
    row: i32,
    segment: EditBeatBarSegmentCache,
    measure_index_before: i64,
) -> Option<EditBeatBarInfo> {
    if row < segment.start_row {
        return None;
    }

    let rel = row - segment.start_row;
    let step = segment.step_rows;
    if step <= 0 || rel % step != 0 {
        return None;
    }

    let bars_drawn = rel / step;
    let measure_frequency = segment.measure_frequency;
    let is_measure = bars_drawn % measure_frequency == 0;
    let frame = if is_measure {
        0
    } else if bars_drawn % 4 == 0 {
        1
    } else if bars_drawn % 2 == 0 {
        2
    } else {
        3
    };
    let measure_index =
        is_measure.then(|| measure_index_before + i64::from(bars_drawn / measure_frequency));
    Some(EditBeatBarInfo {
        frame,
        measure_index,
    })
}

fn gcd(a: i32, b: i32) -> i32 {
    let mut a = i64::from(a).abs();
    let mut b = i64::from(b).abs();
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.clamp(1, i64::from(i32::MAX)) as i32
}

pub(crate) fn edit_bar_candidate_step_rows(segments: &[TimeSignatureSegment]) -> i32 {
    let mut out = bar_step_rows(sig_at(segments, 0));
    for i in 0..sig_count(segments) {
        // One is final: every remaining GCD will also be one.
        if out == 1 {
            return 1;
        }
        let sig = sig_at(segments, i);
        out = gcd(out, bar_step_rows(sig));
        out = gcd(out, beat_to_note_row(sig.beat));
    }
    out.max(1)
}

pub(crate) fn edit_bar_scroll_speed(
    speed: ScrollSpeedSetting,
    current_bpm: f32,
    music_rate: f32,
) -> f32 {
    match speed {
        ScrollSpeedSetting::XMod(multiplier) => multiplier,
        ScrollSpeedSetting::MMod(_) => speed.beat_multiplier(current_bpm, music_rate),
        ScrollSpeedSetting::CMod(_) => 4.0,
    }
    .max(0.0)
}

pub(crate) fn beat_scroll_travel(note_beat: f32, current_beat: f32, scroll_speed: f32) -> f32 {
    (note_beat - current_beat) * ScrollSpeedSetting::ARROW_SPACING * scroll_speed
}

pub(crate) fn edit_beat_scroll_travel(note_beat: f32, current_beat: f32) -> f32 {
    beat_scroll_travel(note_beat, current_beat, 1.0)
}

pub(crate) fn scaled_edit_bar_alpha(scroll_speed: f32, visible_at: f32, full_at: f32) -> f32 {
    ((scroll_speed - visible_at) / (full_at - visible_at)).clamp(0.0, 1.0)
}

fn measure_line_plan(request: &MeasureComposeRequest<'_, '_>) -> MeasureLinePlan {
    if request.mode == MeasureLineMode::Edit {
        let edit_candidate_step_rows = edit_bar_candidate_step_rows(request.time_signatures);
        let speed = edit_bar_scroll_speed(
            request.scroll_speed,
            request.scroll_reference_bpm,
            request.music_rate,
        );
        return MeasureLinePlan {
            edit: true,
            alpha_measure: 1.0,
            alpha_quarter: 1.0,
            alpha_eighth: scaled_edit_bar_alpha(speed, 1.0, 2.0),
            alpha_sixteenth: scaled_edit_bar_alpha(speed, 2.0, 4.0),
            line_step: note_row_to_beat(edit_candidate_step_rows),
            normal_unit_scale: 1,
            edit_candidate_step_rows,
        };
    }
    normal_measure_line_plan_for_travel(
        request.mode,
        request.travel,
        request.displayed_beat_monotonic,
    )
}

fn normal_measure_line_plan(mode: MeasureLineMode) -> MeasureLinePlan {
    let (alpha_measure, alpha_quarter, alpha_eighth, line_step, normal_unit_scale) = match mode {
        MeasureLineMode::Off => (0.0, 0.0, 0.0, 0.5, 1),
        MeasureLineMode::Measure => (0.75, 0.0, 0.0, 4.0, 8),
        MeasureLineMode::Quarter => (0.75, 0.5, 0.0, 1.0, 2),
        MeasureLineMode::Eighth => (0.75, 0.5, 0.125, 0.5, 1),
        MeasureLineMode::Edit => unreachable!("edit mode has a timing-derived plan"),
    };
    MeasureLinePlan {
        edit: false,
        alpha_measure,
        alpha_quarter,
        alpha_eighth,
        alpha_sixteenth: 0.0,
        line_step,
        normal_unit_scale,
        edit_candidate_step_rows: 1,
    }
}

fn normal_measure_line_plan_for_travel(
    mode: MeasureLineMode,
    travel: &ScrollTravel<'_>,
    displayed_beat_monotonic: bool,
) -> MeasureLinePlan {
    let mut plan = normal_measure_line_plan(mode);
    if !travel.supports_sparse_measure_line_candidates(displayed_beat_monotonic) {
        plan.line_step = 0.5;
        plan.normal_unit_scale = 1;
    }
    plan
}

fn measure_groups(request: &MeasureComposeRequest<'_, '_>) -> [Option<MeasureGroup>; 2] {
    let count = request
        .num_cols
        .min(request.column_xs.len())
        .min(request.column_dirs.len())
        .min(request.column_receptor_ys.len());
    let mut groups: [Option<MeasureGroup>; 2] = [None, None];
    for i in 0..count {
        let x = request.column_xs[i] * request.spacing_multiplier;
        let group_index =
            usize::from(request.column_dirs[i] < 0.0 || request.column_dirs[i].is_nan());
        match &mut groups[group_index] {
            Some(group) => {
                group.min_x = group.min_x.min(x);
                group.max_x = group.max_x.max(x);
            }
            slot @ None => {
                *slot = Some(MeasureGroup {
                    min_x: x,
                    max_x: x,
                    receptor_y: request.column_receptor_ys[i],
                    direction: if group_index == 0 { 1.0 } else { -1.0 },
                });
            }
        }
    }
    groups
}

fn group_geometry(
    request: &MeasureComposeRequest<'_, '_>,
    group: MeasureGroup,
) -> Option<(f32, f32)> {
    let center_x_offset = f32::midpoint(group.min_x, group.max_x) * request.field_zoom;
    let width =
        ((group.max_x - group.min_x) + ScrollSpeedSetting::ARROW_SPACING) * request.field_zoom;
    (width.is_finite() && width > 0.0)
        .then_some((request.playfield_center_x + center_x_offset, width))
}

fn candidate_for_unit(
    unit: i64,
    plan: MeasureLinePlan,
    edit_cursor: Option<&mut EditBeatBarCursor<'_>>,
) -> Option<(f32, Option<EditBeatBarInfo>)> {
    if !plan.edit {
        return Some(((unit as f32) * plan.line_step, None));
    }
    let row = unit
        .checked_mul(i64::from(plan.edit_candidate_step_rows))
        .and_then(|row| i32::try_from(row).ok())?;
    Some((note_row_to_beat(row), Some(edit_cursor?.info_for_row(row)?)))
}

fn line_alpha(unit: i64, info: Option<EditBeatBarInfo>, plan: MeasureLinePlan) -> f32 {
    if plan.edit {
        return info.map_or(0.0, |info| match info.frame {
            0 => plan.alpha_measure,
            1 => plan.alpha_quarter,
            2 => plan.alpha_eighth,
            _ => plan.alpha_sixteenth,
        });
    }
    let eighth_unit = unit.rem_euclid(8) * plan.normal_unit_scale;
    match eighth_unit.rem_euclid(8) {
        0 => plan.alpha_measure,
        2 | 4 | 6 => plan.alpha_quarter,
        _ => plan.alpha_eighth,
    }
}

fn line_thickness(frame: u32, plan: MeasureLinePlan, field_zoom: f32) -> f32 {
    if !plan.edit {
        return (2.0 * field_zoom).max(1.0);
    }
    match frame {
        0 => (3.0 * field_zoom).max(1.0),
        1 => (2.0 * field_zoom).max(1.0),
        _ => field_zoom.max(1.0),
    }
}

fn append_line_candidate(
    actors: &mut Vec<Actor>,
    draws: &mut Vec<FlatDraw>,
    request: &MeasureComposeRequest<'_, '_>,
    plan: MeasureLinePlan,
    unit: i64,
    x_center: f32,
    y: f32,
    width: f32,
    info: Option<EditBeatBarInfo>,
    edit_measure_slots: &mut EditMeasureTextSlots,
) {
    let alpha = line_alpha(unit, info, plan);
    if alpha <= 0.0 {
        return;
    }
    let frame = info.map_or(0, |info| info.frame);
    append_beat_bar(
        draws,
        plan.edit,
        frame,
        x_center,
        y,
        width,
        request.field_zoom,
        line_thickness(frame, plan, request.field_zoom),
        alpha,
        crate::style::MEASURE_LINE_Z,
    );
    append_edit_measure_number(
        actors,
        draws,
        edit_measure_slots,
        plan.edit,
        info.and_then(|info| info.measure_index),
        width.fma(-0.5, x_center),
        y,
        request.field_zoom,
        crate::style::MEASURE_LINE_Z,
        request.hud_style.edit_measure_number_font,
    );
}

fn append_group_lines(
    actors: &mut Vec<Actor>,
    draws: &mut Vec<FlatDraw>,
    request: &MeasureComposeRequest<'_, '_>,
    plan: MeasureLinePlan,
    group: MeasureGroup,
    edit_cursor: Option<EditBeatBarCursor<'_>>,
    edit_measure_slots: &mut EditMeasureTextSlots,
) {
    let Some((x_center, width)) = group_geometry(request, group) else {
        return;
    };
    let y_min = -crate::style::MEASURE_LINE_OVERSCAN_Y;
    let y_max = request.screen_height + crate::style::MEASURE_LINE_OVERSCAN_Y;
    let start = crate::hud::fast_floor_f32(request.current_beat / plan.line_step) as i64;
    let mut backward_cursor = edit_cursor;
    let mut forward_cursor = edit_cursor;
    let mut beat_cache = BeatTimeCache::new(request.travel.timing());

    let mut unit = if plan.edit { start.max(0) } else { start };
    let mut iterations = 0;
    while iterations < 2000 {
        if plan.edit && unit < 0 {
            break;
        }
        let Some((beat, info)) = candidate_for_unit(unit, plan, backward_cursor.as_mut()) else {
            break;
        };
        let y = group.y_for_beat(request, beat, &mut beat_cache);
        if !y.is_finite() {
            break;
        }
        if (group.direction >= 0.0 && y < y_min) || (group.direction < 0.0 && y > y_max) {
            break;
        }
        append_line_candidate(
            actors,
            draws,
            request,
            plan,
            unit,
            x_center,
            y,
            width,
            info,
            edit_measure_slots,
        );
        unit -= 1;
        iterations += 1;
    }

    let mut unit = if plan.edit {
        start.max(0) + 1
    } else {
        start + 1
    };
    let mut iterations = 0;
    while iterations < 2000 {
        let Some((beat, info)) = candidate_for_unit(unit, plan, forward_cursor.as_mut()) else {
            break;
        };
        let y = group.y_for_beat(request, beat, &mut beat_cache);
        if !y.is_finite() {
            break;
        }
        if (group.direction >= 0.0 && y > y_max) || (group.direction < 0.0 && y < y_min) {
            break;
        }
        append_line_candidate(
            actors,
            draws,
            request,
            plan,
            unit,
            x_center,
            y,
            width,
            info,
            edit_measure_slots,
        );
        unit += 1;
        iterations += 1;
    }
}

fn cue_thickness(beat: f32, field_zoom: f32) -> f32 {
    let units = beat / 0.5;
    let rounded = units.round();
    let scale = if (units - rounded).abs() <= 1e-3 {
        match (rounded as i64).rem_euclid(8) {
            0 => 3.0,
            2 | 4 | 6 => 2.0,
            _ => 1.0,
        }
    } else {
        1.0
    };
    (scale * field_zoom).max(1.0)
}

fn append_group_cues(
    draws: &mut Vec<FlatDraw>,
    request: &MeasureComposeRequest<'_, '_>,
    group: MeasureGroup,
    ranges: &CueSegmentRanges,
) {
    let Some((x_center, width)) = group_geometry(request, group) else {
        return;
    };
    let y_min = -crate::style::MEASURE_LINE_OVERSCAN_Y;
    let y_max = request.screen_height + crate::style::MEASURE_LINE_OVERSCAN_Y;
    let mut beat_cache = BeatTimeCache::new(request.travel.timing());
    let mut append_cue = |beat: f32, color: [f32; 3]| {
        let y = group.y_for_beat(request, beat, &mut beat_cache);
        if y.is_finite() && y >= y_min && y <= y_max {
            append_cue_bar(
                draws,
                x_center,
                y,
                width,
                cue_thickness(beat, request.field_zoom),
                color,
                request.hud_style.measure_cue_alpha,
                crate::style::MEASURE_LINE_Z,
            );
        }
    };

    for window in request.scrolls[ranges.scrolls.clone()].windows(2) {
        if window[1].ratio != window[0].ratio {
            append_cue(window[1].beat, request.hud_style.measure_cue_scroll_color);
        }
    }
    for window in request.bpms[ranges.bpms.clone()].windows(2) {
        if window[1].1 != window[0].1 {
            append_cue(window[1].0, request.hud_style.measure_cue_bpm_color);
        }
    }
    for delay in &request.delays[ranges.delays.clone()] {
        append_cue(delay.beat, request.hud_style.measure_cue_delay_color);
    }
    for stop in &request.stops[ranges.stops.clone()] {
        append_cue(stop.beat, request.hud_style.measure_cue_stop_color);
    }
}

#[must_use]
pub fn cue_segment_ranges(
    scrolls: &[ScrollSegment],
    bpms: &[(f32, f32)],
    delays: &[DelaySegment],
    stops: &[StopSegment],
    beat_range: Option<(f32, f32)>,
) -> CueSegmentRanges {
    CueSegmentRanges {
        scrolls: transition_segment_range(scrolls, beat_range, |segment| segment.beat),
        bpms: transition_segment_range(bpms, beat_range, |segment| segment.0),
        delays: point_segment_range(delays, beat_range, |segment| segment.beat),
        stops: point_segment_range(stops, beat_range, |segment| segment.beat),
    }
}

fn visible_cue_beat_range(
    request: &MeasureComposeRequest<'_, '_>,
    groups: &[Option<MeasureGroup>; 2],
) -> Option<(f32, f32)> {
    match request.scroll_speed {
        ScrollSpeedSetting::XMod(_) | ScrollSpeedSetting::MMod(_) => {
            if !request.displayed_beat_monotonic {
                return None;
            }
            request.cue_visible_row_range.map(|(low, high)| {
                (
                    note_row_to_beat(low.min(high)),
                    note_row_to_beat(low.max(high)),
                )
            })
        }
        ScrollSpeedSetting::CMod(_) => {
            let y_min = -crate::style::MEASURE_LINE_OVERSCAN_Y;
            let y_max = request.screen_height + crate::style::MEASURE_LINE_OVERSCAN_Y;
            let mut travel_min = f32::INFINITY;
            let mut travel_max = f32::NEG_INFINITY;
            for group in groups.iter().flatten() {
                if !group.direction.is_finite() || group.direction.abs() <= 1e-6 {
                    return None;
                }
                let a = (y_min - request.lane_offset - group.receptor_y) / group.direction;
                let b = (y_max - request.lane_offset - group.receptor_y) / group.direction;
                if !(a.is_finite() && b.is_finite()) {
                    return None;
                }
                travel_min = travel_min.min(a.min(b));
                travel_max = travel_max.max(a.max(b));
            }
            if !(travel_min.is_finite() && travel_max.is_finite() && travel_min <= travel_max) {
                return None;
            }
            request.travel.constant_cue_beat_range(travel_min, travel_max)
        }
    }
}

fn transition_segment_range<T>(
    segments: &[T],
    beat_range: Option<(f32, f32)>,
    beat: impl Fn(&T) -> f32,
) -> Range<usize> {
    let Some((low, high)) = beat_range else {
        return 0..segments.len();
    };
    let first = segments.partition_point(|segment| beat(segment) < low);
    let end = segments.partition_point(|segment| beat(segment) <= high);
    first.saturating_sub(1).min(end)..end
}

fn point_segment_range<T>(
    segments: &[T],
    beat_range: Option<(f32, f32)>,
    beat: impl Fn(&T) -> f32,
) -> Range<usize> {
    let Some((low, high)) = beat_range else {
        return 0..segments.len();
    };
    segments.partition_point(|segment| beat(segment) < low)
        ..segments.partition_point(|segment| beat(segment) <= high)
}

pub(crate) fn compose_measure_lines(
    actors: &mut Vec<Actor>,
    draws: &mut Vec<FlatDraw>,
    request: MeasureComposeRequest<'_, '_>,
) {
    if request.mode == MeasureLineMode::Off && !request.show_cues {
        return;
    }
    let plan = measure_line_plan(&request);
    let groups = measure_groups(&request);
    let start = crate::hud::fast_floor_f32(request.current_beat / plan.line_step) as i64;
    let edit_cursor = plan.edit.then(|| {
        let row = start
            .checked_mul(i64::from(plan.edit_candidate_step_rows))
            .and_then(|row| i32::try_from(row).ok())
            .unwrap_or_default();
        EditBeatBarCursor::new(row, request.time_signatures)
    });
    let mut edit_measure_slots = EditMeasureTextSlots::new(request.edit_measure_text_slot_base);
    if request.mode != MeasureLineMode::Off {
        for group in groups.into_iter().flatten() {
            append_group_lines(
                actors,
                draws,
                &request,
                plan,
                group,
                edit_cursor,
                &mut edit_measure_slots,
            );
        }
    }
    if request.show_cues
        && (request.scrolls.len() > 1
            || request.bpms.len() > 1
            || !request.delays.is_empty()
            || !request.stops.is_empty())
    {
        let ranges = cue_segment_ranges(
            request.scrolls,
            request.bpms,
            request.delays,
            request.stops,
            visible_cue_beat_range(&request, &groups),
        );
        for group in groups.into_iter().flatten() {
            append_group_cues(draws, &request, group, &ranges);
        }
    }
}

#[cfg(test)]
mod tests {
    // Decimal components in these visual fixtures are authored RGB values.
    #![allow(clippy::approx_constant)]

    use super::*;
    use crate::{AccelYParams, ScrollTravelRequest, scroll_travel};
    use deadlib_present::actors::{FlatDraw, FlatSprite};
    use deadsync_rules::timing::{TimingData, TimingSegments};
    use deadsync_core::hud_style::{
        ColumnCueStyle, ColumnFlashLayoutStyle, ColumnFlashStyle, ComboFeedbackStyle,
        CounterHudStyle, ErrorBarLayers, ErrorBarPalette, ErrorBarStyle, JudgmentFeedbackStyle,
        MiniIndicatorStyle,
    };

    const fn style() -> NotefieldHudStyle {
        NotefieldHudStyle {
            field_feedback: None,
            judgment_normal_y: -30.0,
            judgment_reverse_y: 30.0,
            combo_normal_y: 30.0,
            combo_reverse_y: -30.0,
            combo_centered_y: 155.0,
            judgment_height: 40.0,
            error_bar_offset_y: 25.0,
            measure_cue_scroll_color: [0.824, 0.706, 0.549],
            measure_cue_bpm_color: [1.0, 1.0, 0.0],
            measure_cue_delay_color: [1.0, 0.45, 0.75],
            measure_cue_stop_color: [1.0, 0.0, 0.0],
            measure_cue_alpha: 0.7,
            edit_measure_number_font: "edit-font",
            column_cue: ColumnCueStyle {
                top_y: 80.0,
                reverse_anchor_y: 304.0,
                crossover_height_trim: 270.0,
                body_fade: 0.333,
                base_alpha: 0.12,
                normal_color: [0.3, 1.0, 1.0],
                mine_color: [1.0, 0.0, 0.0],
                countdown_normal_y: 160.0,
                countdown_reverse_y: 340.0,
                countdown_color: [1.0, 1.0, 1.0],
                countdown_zoom: 0.5,
                body_z: 90,
                countdown_z: 200,
            },
            column_flash: ColumnFlashStyle {
                default_layout: ColumnFlashLayoutStyle {
                    top_y: 80.0,
                    height_trim: 0.0,
                    reverse_trim: 0.0,
                    fade: 0.333,
                },
                compact_layout: ColumnFlashLayoutStyle {
                    top_y: 70.0,
                    height_trim: 270.0,
                    reverse_trim: 30.0,
                    fade: 0.2,
                },
                reverse_anchor_y: 304.0,
                normal_alpha: 0.66,
                dimmed_alpha: 0.3,
                miss_color: [1.0, 0.0, 0.0],
                decent_color: [0.70, 0.36, 1.0],
                way_off_color: [0.788, 0.522, 0.369],
                great_color: [0.4, 0.788, 0.333],
                excellent_color: [0.886, 0.612, 0.094],
                fantastic_color: [1.0, 1.0, 1.0],
                fantastic_blue_color: [0.129, 0.8, 0.91],
                z: 91,
            },
            counter_hud: CounterHudStyle {
                text_z: 85,
                shadow_len: 1.0,
                base_zoom: 0.35,
                lookahead_zoom_step: 0.05,
                vertical_step_y: 20.0,
                left_column_scale: 4.0 / 3.0,
                horizontal_span: 2.0,
                break_lookahead_color: [0.4, 0.4, 0.4, 1.0],
                break_current_color: [0.5, 0.5, 0.5, 1.0],
                stream_lookahead_color: [0.45, 0.45, 0.45, 1.0],
                ratio_color: [1.0, 1.0, 1.0, 1.0],
                total_color: [0.5, 0.5, 0.5, 1.0],
                broken_y_offset: 15.0,
                broken_vertical_y_offset: -15.0,
                broken_vertical_x_scale: 4.0 / 3.0,
                broken_color: [1.0, 1.0, 1.0, 0.7],
                run_active_color: [1.0, 1.0, 1.0, 1.0],
                run_inactive_color: [0.5, 0.5, 0.5, 1.0],
            },
            mini_indicator: MiniIndicatorStyle {
                column_offset: 1.0,
                under_up_x_offset: -45.0,
                unanchored_x_offset: -12.0,
                failed_color: [0.5, 0.5, 0.5],
                shadow_len: 1.0,
                text_z: 85,
            },
            judgment_feedback: JudgmentFeedbackStyle {
                tap_front_z: 200,
                tap_back_z: 95,
                split_overlay_alpha: 0.5,
                held_miss_normal_y: -50.0,
                held_miss_reverse_y: 110.0,
                held_miss_z: 196,
                hold_normal_y: -90.0,
                hold_reverse_y: 90.0,
                hold_z: 195,
                hold_initial_zoom: 25.6 / 140.0,
                hold_final_zoom: 32.0 / 140.0,
            },
            combo_feedback: ComboFeedbackStyle {
                threshold: 4,
                milestone_z: 89,
                number_z: 90,
                number_zoom: 0.75,
                shadow_len: 1.0,
                miss_color: [1.0, 0.0, 0.0, 1.0],
                burst_duration: 0.5,
                burst_start_zoom: 2.0,
                burst_end_zoom: 1.0,
                burst_start_alpha: 0.5,
                burst_rotation_deg: 90.0,
                hundred_start_zoom: 0.25,
                hundred_end_zoom: 2.0,
                hundred_start_alpha: 0.6,
                hundred_start_rotation_deg: 10.0,
                mini_duration: 0.4,
                mini_start_zoom: 0.25,
                mini_end_zoom: 1.8,
                mini_start_alpha: 1.0,
                mini_start_rotation_deg: 10.0,
                thousand_start_zoom: 0.25,
                thousand_end_zoom: 3.0,
                thousand_start_alpha: 0.7,
                thousand_x_travel: 100.0,
            },
            error_bar: ErrorBarStyle {
                colorful_width: 160.0,
                colorful_height: 10.0,
                average_width: 325.0,
                average_height: 7.0,
                monochrome_width: 240.0,
                tick_width: 2.0,
                colorful_border_size: 4.0,
                average_tick_padding: 4.0,
                monochrome_border_size: 2.0,
                monochrome_center_width: 2.0,
                monochrome_line_width: 1.0,
                colorful_tick_duration: 0.5,
                monochrome_tick_duration: 0.75,
                average_tick_extra_height: 75.0,
                monochrome_background_alpha: 0.5,
                line_alpha: 0.3,
                lines_fade_start: 2.5,
                lines_fade_duration: 0.5,
                label_fade_duration: 0.5,
                label_hold: 2.0,
                label_x_ratio: 0.25,
                label_zoom: 0.7,
                center_tick_width: 1.0,
                highlight_inactive_alpha: 0.3,
                offset_indicator_duration: 0.5,
                offset_indicator_gap: 6.0,
                offset_indicator_zoom: 0.25,
                offset_indicator_shadow_len: 1.0,
                long_average_tick_duration: 0.5,
                long_average_tick_extra_height: 65.0,
                long_average_tick_width: 1.0,
                text_duration: 0.5,
                text_x_offset: 40.0,
                text_zoom: 0.25,
                text_shadow_len: 1.0,
                background_color: [0.0, 0.0, 0.0, 1.0],
                monochrome_center_color: [0.5, 0.5, 0.5, 1.0],
                monochrome_line_color: [1.0, 1.0, 1.0, 1.0],
                label_color: [1.0, 1.0, 1.0, 1.0],
                colorful_tick_color: [0.698, 0.0, 0.0, 1.0],
                average_center_tick_color: [1.0, 1.0, 1.0, 0.3],
                long_average_tick_color: [0.0, 0.0, 1.0, 1.0],
                text_early_color: [0.024, 0.416, 0.957, 1.0],
                text_late_color: [1.0, 0.353, 0.306, 1.0],
                text_scaled_early_color: [0.0, 0.318, 0.859, 1.0],
                text_scaled_late_color: [1.0, 0.086, 0.02, 1.0],
                palette: ErrorBarPalette {
                    fantastic_blue: [0.129, 0.8, 0.91, 1.0],
                    fa_plus_white: [1.0, 1.0, 1.0, 1.0],
                    excellent: [0.886, 0.612, 0.094, 1.0],
                    great: [0.4, 0.788, 0.333, 1.0],
                    decent: [0.706, 0.361, 1.0, 1.0],
                    way_off: [0.788, 0.522, 0.369, 1.0],
                },
                label_font: "game",
                offset_indicator_font: "wendy",
                text_font: "wendy",
                early_label: "Early",
                late_label: "Late",
                front_layers: ErrorBarLayers {
                    background: 180,
                    band: 181,
                    line: 182,
                    tick: 183,
                    text: 184,
                },
                back_layers: ErrorBarLayers {
                    background: 86,
                    band: 87,
                    line: 88,
                    tick: 89,
                    text: 90,
                },
                average_z: 88,
            },
        }
    }

    fn timing() -> TimingData {
        TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: vec![(0.0, 120.0)],
                ..TimingSegments::default()
            },
            &[],
        )
    }

    fn travel_request(timing: &TimingData, speed: ScrollSpeedSetting) -> ScrollTravelRequest<'_> {
        ScrollTravelRequest {
            timing,
            accel: AccelYParams::default(),
            random_speed: 0.0,
            stage_seed: 0,
            scroll_speed: speed,
            current_time_ns: timing.get_time_for_beat_ns(0.0),
            visible_beat: 0.0,
            search_beat: 0.0,
            scroll_reference_bpm: 120.0,
            music_rate: 1.0,
            edit_beat_spacing: matches!(speed, ScrollSpeedSetting::XMod(3.0)),
            draw_distance_after_targets: 400.0,
            draw_distance_before_targets: 400.0,
            field_zoom: 1.0,
            expand_seconds: 0.0,
            effect_height: 640.0,
            screen_height: 480.0,
            note_count_stats: &[],
            arrow_effect_time_s: 0.0,
            tipsy_time_s: None,
            lane_tipsy: 0.0,
            lane_tipsy_offset: 0.0,
            lane_tipsy_speed: 0.0,
            lane_move_y: &[],
        }
    }

    fn travel(timing: &TimingData, speed: ScrollSpeedSetting) -> ScrollTravel<'_> {
        scroll_travel(travel_request(timing, speed))
    }

    fn request<'a, 'travel>(
        mode: MeasureLineMode,
        travel: &'a ScrollTravel<'travel>,
        column_dirs: &'a [f32],
        column_receptor_ys: &'a [f32],
    ) -> MeasureComposeRequest<'a, 'travel> {
        static COLUMN_XS: [f32; 4] = [-96.0, -32.0, 32.0, 96.0];
        const TEST_STYLE: NotefieldHudStyle = style();
        MeasureComposeRequest {
            mode,
            show_cues: false,
            hud_style: &TEST_STYLE,
            column_xs: &COLUMN_XS,
            column_dirs,
            column_receptor_ys,
            lane_offset: travel.lane_offset(0),
            num_cols: 4,
            spacing_multiplier: 1.0,
            field_zoom: 1.0,
            playfield_center_x: 320.0,
            screen_height: 480.0,
            current_beat: 0.0,
            scroll_speed: ScrollSpeedSetting::XMod(1.0),
            scroll_reference_bpm: 120.0,
            music_rate: 1.0,
            time_signatures: &[],
            bpms: &[],
            stops: &[],
            delays: &[],
            scrolls: &[],
            displayed_beat_monotonic: true,
            cue_visible_row_range: None,
            edit_measure_text_slot_base: 0,
            travel,
        }
    }

    type SpriteParts = ([f32; 2], [f32; 2], [f32; 4], i16);

    fn sprite_parts(draw: &FlatDraw) -> Option<SpriteParts> {
        let FlatDraw::Sprite(FlatSprite {
            center,
            size,
            tint,
            z,
            ..
        }) = draw
        else {
            return None;
        };
        Some((*center, *size, *tint, *z))
    }

    #[test]
    fn measure_and_cue_positions_match_uncached_lane_offsets_bitwise() {
        let timing = timing();
        let dirs = [1.0, 1.0, -1.0, -1.0];
        let receptors = [100.125, 100.125, 380.375, 380.375];
        let bpms = [(0.0, 120.0), (2.0, 180.0)];
        let stops = [StopSegment {
            beat: 3.0,
            duration: 0.25,
        }];
        for speed in [
            ScrollSpeedSetting::XMod(1.0),
            ScrollSpeedSetting::CMod(120.0),
            ScrollSpeedSetting::MMod(120.0),
        ] {
            for (tipsy, move_y) in [
                (0.0, -0.0),
                (0.625, 0.25),
                (-0.75, -0.25),
                (f32::NAN, f32::NAN),
                (f32::INFINITY, f32::NEG_INFINITY),
            ] {
                for arrow_time in [0.37, 12_345.75] {
                    let mut visual = deadsync_gameplay::VisualEffects {
                        tipsy,
                        ..deadsync_gameplay::VisualEffects::default()
                    };
                    visual.move_y_cols.fill(9.0);
                    visual.move_y_cols[0] = move_y;
                    let travel = scroll_travel(ScrollTravelRequest {
                        arrow_effect_time_s: arrow_time,
                        lane_tipsy: tipsy,
                        lane_tipsy_offset: 0.0,
                        lane_tipsy_speed: 0.0,
                        lane_move_y: &visual.move_y_cols,
                        ..travel_request(&timing, speed)
                    });
                    let mut lane_offsets = [0.0; 4];
                    crate::fill_gameplay_lane_effects(
                        &visual,
                        arrow_time,
                        1.0,
                        4,
                        &mut [crate::VisualEffectParams::default(); 4],
                        &mut lane_offsets,
                        &mut [0.0; 4],
                        &mut [0.0; 4],
                    );
                    let mut request = request(MeasureLineMode::Measure, &travel, &dirs, &receptors);
                    request.lane_offset = lane_offsets[0];
                    request.scroll_speed = speed;
                    request.show_cues = true;
                    request.bpms = &bpms;
                    request.stops = &stops;
                    let mut actors = Vec::new();
                    let mut draws = Vec::new();
                    compose_measure_lines(&mut actors, &mut draws, request);
                    assert!(actors.is_empty());

                    // Use the established 400px overscan, including offscreen
                    // measures, then BPM/stop cues. Both groups use lane 0.
                    let mut expected = Vec::new();
                    for beats in [
                        &[0.0, -4.0, -8.0, -12.0, -16.0, 4.0, 8.0, 12.0, 16.0][..],
                        &[2.0, 3.0][..],
                    ] {
                        for (direction, receptor) in [(1.0, receptors[0]), (-1.0, receptors[2])] {
                            for &beat in beats {
                                let y = travel.lane_y_for_beat(0, beat, receptor, direction);
                                if (-400.0..=880.0).contains(&y) {
                                    expected.push(y.to_bits());
                                }
                            }
                        }
                    }
                    let actual: Vec<_> = draws
                        .iter()
                        .map(|draw| {
                            sprite_parts(draw).expect("measure or cue sprite").0[1].to_bits()
                        })
                        .collect();
                    assert_eq!(
                        actual, expected,
                        "speed={speed:?}, tipsy={tipsy}, move_y={move_y}, time={arrow_time}"
                    );
                }
            }
        }
    }

    #[test]
    fn compose_modes_keep_measure_quarter_and_eighth_fingerprints() {
        let timing = timing();
        let travel = travel(&timing, ScrollSpeedSetting::XMod(1.0));
        let dirs = [1.0; 4];
        let receptors = [100.0; 4];
        let mut counts = Vec::new();

        for (mode, expected_alpha) in [
            (MeasureLineMode::Measure, 0.75),
            (MeasureLineMode::Quarter, 0.75),
            (MeasureLineMode::Eighth, 0.75),
        ] {
            let mut actors = Vec::new();
            let mut draws = Vec::new();
            compose_measure_lines(
                &mut actors,
                &mut draws,
                request(mode, &travel, &dirs, &receptors),
            );
            assert!(actors.is_empty());
            counts.push(draws.len());
            let current = draws
                .iter()
                .filter_map(sprite_parts)
                .find(|(offset, _, _, _)| (offset[1] - 100.0).abs() <= 0.001)
                .expect("current-beat measure line");
            assert_eq!(current.0, [320.0, 100.0]);
            assert_eq!(current.1, [256.0, 2.0]);
            assert_eq!(current.2, [1.0, 1.0, 1.0, expected_alpha]);
            assert_eq!(current.3, 80);
        }

        assert_eq!(counts, [5, 20, 40]);
    }

    #[test]
    fn visible_subdivision_steps_preserve_normal_measure_line_output() {
        let timing = timing();
        let travel = travel(&timing, ScrollSpeedSetting::XMod(1.0));

        for mode in [
            MeasureLineMode::Measure,
            MeasureLineMode::Quarter,
            MeasureLineMode::Eighth,
        ] {
            for (current_beat, direction, receptor_y) in
                [(-3.75, 1.0, 100.0), (0.3, -1.0, 380.0), (17.9, 1.0, 100.0)]
            {
                let directions = [direction; 4];
                let receptors = [receptor_y; 4];
                let mut request = request(mode, &travel, &directions, &receptors);
                request.current_beat = current_beat;
                let group = measure_groups(&request)
                    .into_iter()
                    .flatten()
                    .next()
                    .expect("measure-line group");
                let planned = measure_line_plan(&request);
                let mut full_density = planned;
                full_density.line_step = 0.5;
                full_density.normal_unit_scale = 1;

                let mut expected = Vec::new();
                let mut actual = Vec::new();
                let mut expected_text = Vec::new();
                let mut actual_text = Vec::new();
                let mut expected_slots = EditMeasureTextSlots::new(0);
                let mut actual_slots = EditMeasureTextSlots::new(0);
                append_group_lines(
                    &mut expected_text,
                    &mut expected,
                    &request,
                    full_density,
                    group,
                    None,
                    &mut expected_slots,
                );
                append_group_lines(
                    &mut actual_text,
                    &mut actual,
                    &request,
                    planned,
                    group,
                    None,
                    &mut actual_slots,
                );
                assert!(expected_text.is_empty());
                assert!(actual_text.is_empty());
                assert_eq!(
                    expected.iter().filter_map(sprite_parts).collect::<Vec<_>>(),
                    actual.iter().filter_map(sprite_parts).collect::<Vec<_>>(),
                    "mode={mode:?}, beat={current_beat}, direction={direction}",
                );
            }
        }
    }

    #[test]
    fn sparse_measure_line_candidates_fall_back_for_nonmonotonic_travel() {
        let timing = timing();
        let directions = [1.0; 4];
        let receptors = [100.0; 4];
        let boomerang = scroll_travel(ScrollTravelRequest {
            timing: &timing,
            accel: AccelYParams {
                boomerang: 1.0,
                ..AccelYParams::default()
            },
            random_speed: 0.0,
            stage_seed: 0,
            scroll_speed: ScrollSpeedSetting::XMod(1.0),
            current_time_ns: timing.get_time_for_beat_ns(0.0),
            visible_beat: 0.0,
            search_beat: 0.0,
            scroll_reference_bpm: 120.0,
            music_rate: 1.0,
            edit_beat_spacing: false,
            draw_distance_after_targets: 400.0,
            draw_distance_before_targets: 400.0,
            field_zoom: 1.0,
            expand_seconds: 0.0,
            effect_height: 640.0,
            screen_height: 480.0,
            note_count_stats: &[],
            arrow_effect_time_s: 0.0,
            tipsy_time_s: None,
            lane_tipsy: 0.0,
            lane_tipsy_offset: 0.0,
            lane_tipsy_speed: 0.0,
            lane_move_y: &[],
        });
        let boomerang_request = request(
            MeasureLineMode::Measure,
            &boomerang,
            &directions,
            &receptors,
        );
        let boomerang_plan = measure_line_plan(&boomerang_request);
        assert_eq!(boomerang_plan.line_step, 0.5);
        assert_eq!(boomerang_plan.normal_unit_scale, 1);

        let xmod = travel(&timing, ScrollSpeedSetting::XMod(1.0));
        let mut nonmonotonic_scroll_request =
            request(MeasureLineMode::Measure, &xmod, &directions, &receptors);
        nonmonotonic_scroll_request.displayed_beat_monotonic = false;
        let nonmonotonic_scroll_plan = measure_line_plan(&nonmonotonic_scroll_request);
        assert_eq!(nonmonotonic_scroll_plan.line_step, 0.5);
        assert_eq!(nonmonotonic_scroll_plan.normal_unit_scale, 1);
    }

    #[test]
    fn only_edit_measure_line_plans_compute_the_time_signature_stride() {
        let timing = timing();
        let travel = travel(&timing, ScrollSpeedSetting::XMod(1.0));
        let dirs = [1.0; 4];
        let receptors = [100.0; 4];
        let time_signatures = [
            TimeSignatureSegment {
                beat: 0.0,
                numerator: 4,
                denominator: 4,
            },
            TimeSignatureSegment {
                beat: 4.0,
                numerator: 7,
                denominator: 8,
            },
        ];

        for mode in [
            MeasureLineMode::Off,
            MeasureLineMode::Measure,
            MeasureLineMode::Quarter,
            MeasureLineMode::Eighth,
        ] {
            let mut request = request(mode, &travel, &dirs, &receptors);
            request.time_signatures = &time_signatures;
            let plan = measure_line_plan(&request);
            assert!(!plan.edit);
            assert_eq!(plan.edit_candidate_step_rows, 1);
        }

        let mut request = request(MeasureLineMode::Edit, &travel, &dirs, &receptors);
        request.time_signatures = &time_signatures;
        let plan = measure_line_plan(&request);
        assert!(plan.edit);
        assert_eq!(
            plan.edit_candidate_step_rows,
            edit_bar_candidate_step_rows(&time_signatures)
        );
    }

    #[test]
    fn compose_edit_mode_emits_dashes_and_direct_measure_numbers() {
        let timing = timing();
        let travel = travel(&timing, ScrollSpeedSetting::XMod(3.0));
        let dirs = [1.0; 4];
        let receptors = [100.0; 4];
        let mut request = request(MeasureLineMode::Edit, &travel, &dirs, &receptors);
        request.scroll_speed = ScrollSpeedSetting::XMod(3.0);
        let mut actors = Vec::new();
        let mut draws = Vec::new();
        compose_measure_lines(&mut actors, &mut draws, request);

        assert!(draws.len() > 1, "edit subdivisions should emit dashed bars");
        assert!(actors.is_empty());
        assert!(draws.iter().any(|draw| matches!(
            draw,
            FlatDraw::PreparedU32(text)
                if text.font == "edit-font" && text.text.as_str() == "0" && text.z == 81
        )));
    }

    #[test]
    fn compose_measure_lines_splits_mixed_scroll_directions() {
        let timing = timing();
        let travel = travel(&timing, ScrollSpeedSetting::XMod(1.0));
        let dirs = [1.0, 1.0, -1.0, -1.0];
        let receptors = [100.0, 100.0, 380.0, 380.0];
        let mut actors = Vec::new();
        let mut draws = Vec::new();
        compose_measure_lines(
            &mut actors,
            &mut draws,
            request(MeasureLineMode::Measure, &travel, &dirs, &receptors),
        );
        assert!(actors.is_empty());
        let fingerprints: Vec<_> = draws.iter().filter_map(sprite_parts).collect();

        assert!(
            fingerprints
                .iter()
                .any(|(offset, size, tint, z)| *offset == [256.0, 100.0]
                    && *size == [128.0, 2.0]
                    && *tint == [1.0, 1.0, 1.0, 0.75]
                    && *z == 80)
        );
        assert!(
            fingerprints
                .iter()
                .any(|(offset, size, tint, z)| *offset == [384.0, 380.0]
                    && *size == [128.0, 2.0]
                    && *tint == [1.0, 1.0, 1.0, 0.75]
                    && *z == 80)
        );
    }
    #[test]
    fn coincident_cues_keep_scroll_bpm_delay_stop_priority() {
        let timing = timing();
        let travel = travel(&timing, ScrollSpeedSetting::XMod(1.0));
        let dirs = [1.0; 4];
        let receptors = [100.0; 4];
        let bpms = [(0.0, 120.0), (4.0, 180.0)];
        let stops = [StopSegment {
            beat: 4.0,
            duration: 0.25,
        }];
        let delays = [DelaySegment {
            beat: 4.0,
            duration: 0.125,
        }];
        let scrolls = [
            ScrollSegment {
                beat: 0.0,
                ratio: 1.0,
            },
            ScrollSegment {
                beat: 4.0,
                ratio: 0.5,
            },
        ];
        let mut request = request(MeasureLineMode::Off, &travel, &dirs, &receptors);
        request.show_cues = true;
        request.bpms = &bpms;
        request.stops = &stops;
        request.delays = &delays;
        request.scrolls = &scrolls;
        let mut actors = Vec::new();
        let mut draws = Vec::new();
        compose_measure_lines(&mut actors, &mut draws, request);
        assert!(actors.is_empty());

        let tints: Vec<_> = draws
            .iter()
            .filter_map(sprite_parts)
            .map(|(_, _, tint, _)| tint)
            .collect();
        assert_eq!(
            tints,
            [
                [0.824, 0.706, 0.549, 0.7],
                [1.0, 1.0, 0.0, 0.7],
                [1.0, 0.45, 0.75, 0.7],
                [1.0, 0.0, 0.0, 0.7],
            ]
        );
    }

    #[test]
    fn cmod_cue_culling_matches_unculled_scan_across_bpm_stops_delays_and_rates() {
        let bpms: Vec<(f32, f32)> = (0..64)
            .map(|i| (i as f32 * 4.0, if i % 3 == 0 { 95.0 } else if i % 3 == 1 { 210.0 } else { 150.0 }))
            .collect();
        let stops: Vec<StopSegment> = (0..20)
            .map(|i| StopSegment {
                beat: i as f32 * 11.0 + 2.5,
                duration: 0.15 + (i % 4) as f32 * 0.05,
            })
            .collect();
        let delays: Vec<DelaySegment> = (0..15)
            .map(|i| DelaySegment {
                beat: i as f32 * 15.0 + 6.0,
                duration: 0.1 + (i % 3) as f32 * 0.07,
            })
            .collect();
        let scrolls: Vec<ScrollSegment> = (0..24)
            .map(|i| ScrollSegment {
                beat: i as f32 * 9.0,
                ratio: if i % 2 == 0 { 1.0 } else { 0.5 },
            })
            .collect();
        let timing = TimingData::from_segments(
            0.0,
            0.0,
            &TimingSegments {
                bpms: bpms.clone(),
                stops: stops.clone(),
                delays: delays.clone(),
                scrolls: scrolls.clone(),
                ..TimingSegments::default()
            },
            &[],
        );
        let dirs_sets = [[1.0, 1.0, 1.0, 1.0], [-1.0, -1.0, -1.0, -1.0], [1.0, 1.0, -1.0, -1.0]];
        let receptors_sets = [[100.0; 4], [380.0; 4], [100.0, 100.0, 380.0, 380.0]];
        for (dirs, receptors) in dirs_sets.into_iter().zip(receptors_sets) {
            for rate in [0.75, 1.0, 1.4] {
                for beat in [0.0, 12.25, 47.5, 123.75, 220.0] {
                    let speed = ScrollSpeedSetting::CMod(650.0);
                    let mut req = travel_request(&timing, speed);
                    req.visible_beat = beat;
                    req.search_beat = beat;
                    req.current_time_ns = timing.get_time_for_beat_ns(beat);
                    req.music_rate = rate;
                    let travel = scroll_travel(req);
                    let mut mreq = request(MeasureLineMode::Off, &travel, &dirs, &receptors);
                    mreq.current_beat = beat;
                    mreq.scroll_speed = speed;
                    mreq.music_rate = rate;
                    mreq.show_cues = true;
                    mreq.bpms = &bpms;
                    mreq.stops = &stops;
                    mreq.delays = &delays;
                    mreq.scrolls = &scrolls;

                    let groups = measure_groups(&mreq);
                    let culled = visible_cue_beat_range(&mreq, &groups);
                    assert!(culled.is_some(), "expected CMod cue range for beat={beat} rate={rate}");
                    let culled_ranges = cue_segment_ranges(&scrolls, &bpms, &delays, &stops, culled);
                    let full_ranges = cue_segment_ranges(&scrolls, &bpms, &delays, &stops, None);

                    let mut culled_draws = Vec::new();
                    let mut full_draws = Vec::new();
                    for group in groups.into_iter().flatten() {
                        append_group_cues(&mut culled_draws, &mreq, group, &culled_ranges);
                        append_group_cues(&mut full_draws, &mreq, group, &full_ranges);
                    }
                    let culled_bits: Vec<_> = culled_draws
                        .iter()
                        .map(|d| sprite_parts(d).map(|(c, s, t, z)| (c.map(f32::to_bits), s.map(f32::to_bits), t.map(f32::to_bits), z)))
                        .collect();
                    let full_bits: Vec<_> = full_draws
                        .iter()
                        .map(|d| sprite_parts(d).map(|(c, s, t, z)| (c.map(f32::to_bits), s.map(f32::to_bits), t.map(f32::to_bits), z)))
                        .collect();
                    assert_eq!(culled_bits, full_bits, "CMod cue culling mismatch beat={beat} rate={rate}");
                }
            }
        }
    }
}
