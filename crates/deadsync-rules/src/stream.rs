#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamSegment {
    start_and_break: u32,
    end: u32,
}

impl StreamSegment {
    const BREAK_FLAG: u32 = 1 << 31;

    #[must_use]
    /// # Panics
    ///
    /// Panics if the function's input or state invariants are violated.
    pub const fn new(start: u32, end: u32, is_break: bool) -> Self {
        assert!(
            start < Self::BREAK_FLAG,
            "stream segment start exceeds 31 bits"
        );
        Self {
            start_and_break: start | if is_break { Self::BREAK_FLAG } else { 0 },
            end,
        }
    }

    #[must_use]
    pub const fn start(self) -> u32 {
        self.start_and_break & !Self::BREAK_FLAG
    }

    #[must_use]
    pub const fn end(self) -> u32 {
        self.end
    }

    #[must_use]
    pub const fn is_break(self) -> bool {
        self.start_and_break & Self::BREAK_FLAG != 0
    }
}

/// Owned stream data prepared for gameplay counters and `ZMod` progress.
#[derive(Debug, Default, PartialEq)]
pub struct StreamOutputs {
    pub counter_segments: Vec<StreamSegment>,
    pub zmod_segments: Vec<StreamSegment>,
    pub total_stream: f32,
    pub total_break: f32,
}

#[must_use]
pub fn measure_densities(data: &[u8], lanes: usize) -> Vec<usize> {
    match lanes {
        5 => measure_densities_impl::<5>(data),
        8 => measure_densities_impl::<8>(data),
        10 => measure_densities_impl::<10>(data),
        _ => measure_densities_impl::<4>(data),
    }
}

/// Counts non-empty rows per measure, saturated at the highest stream threshold.
#[must_use]
pub fn stream_measure_densities(data: &[u8], lanes: usize) -> Vec<u8> {
    match lanes {
        5 => stream_measure_densities_impl::<5>(data),
        8 => stream_measure_densities_impl::<8>(data),
        10 => stream_measure_densities_impl::<10>(data),
        _ => stream_measure_densities_impl::<4>(data),
    }
}

/// Returns the measure's one-based position and total length within a stream run.
///
/// Note data is scanned only until the requested measure's run ends. The query
/// does not materialize either the full density list or the segment list.
#[must_use]
pub fn stream_run_progress(
    data: &[u8],
    lanes: usize,
    threshold: usize,
    current_measure: usize,
) -> Option<(usize, usize)> {
    if data.is_empty() {
        return (threshold == 0 && current_measure == 0).then_some((1, 1));
    }
    match lanes {
        5 => stream_run_progress_impl::<5>(data, threshold, current_measure),
        8 => stream_run_progress_impl::<8>(data, threshold, current_measure),
        10 => stream_run_progress_impl::<10>(data, threshold, current_measure),
        _ => stream_run_progress_impl::<4>(data, threshold, current_measure),
    }
}

#[must_use]
pub fn stream_sequences_threshold(measures: &[u8], threshold: usize) -> Vec<StreamSegment> {
    collect_stream_segments(measures, threshold, |_| {})
}

/// Collects the segments in one exact allocation, or none without a stream.
fn collect_stream_segments(
    measures: &[u8],
    threshold: usize,
    mut visit: impl FnMut(StreamSegment),
) -> Vec<StreamSegment> {
    let count = count_stream_segments(measures, threshold);
    let mut segments = Vec::with_capacity(count);
    if count != 0 {
        for_each_stream_segment(measures, threshold, |segment| {
            visit(segment);
            segments.push(segment);
        });
    }
    segments
}

/// Builds optional measure-counter and `ZMod` output in one density traversal.
pub fn stream_outputs_full_measures(
    measures: &[u8],
    counter_threshold: Option<usize>,
    constant_bpm: bool,
    include_zmod: bool,
) -> StreamOutputs {
    if !include_zmod {
        return StreamOutputs {
            counter_segments: counter_threshold.map_or_else(Vec::new, |threshold| {
                stream_sequences_threshold(measures, threshold)
            }),
            ..StreamOutputs::default()
        };
    }

    let (threshold, multiplier) = zmod_params(measures, constant_bpm);
    let (zmod_segments, total_stream, total_break) =
        build_zmod_totals(measures, threshold, multiplier);
    let counter_segments = match counter_threshold {
        None => Vec::new(),
        Some(counter) if counter == threshold => zmod_segments.clone(),
        Some(counter) => stream_sequences_threshold(measures, counter),
    };
    StreamOutputs {
        counter_segments,
        zmod_segments,
        total_stream,
        total_break,
    }
}

/// The number of segments that [`for_each_stream_segment`] visits.
fn count_stream_segments(measures: &[u8], threshold: usize) -> usize {
    let Ok(threshold) = u8::try_from(threshold) else {
        return 0;
    };
    let in_stream = |density: u8| density >= threshold;
    let [first, rest @ ..] = measures else {
        return 0;
    };
    // A run starts after a measure below the threshold, and follows a break if
    // the measure before that is below it too.
    let mut count = usize::from(in_stream(*first));
    if let Some(&second) = rest.first() {
        count += usize::from(in_stream(second) & !in_stream(*first));
    }
    // Three equally long views let the compiler compare many measures at once.
    let len = measures.len().saturating_sub(2);
    count += measures[..len]
        .iter()
        .zip(&measures[1..][..len])
        .zip(&measures[measures.len() - len..])
        .map(|((&two_before, &before), &density)| {
            let starts = in_stream(density) & !in_stream(before);
            u32::from(starts) + u32::from(starts & !in_stream(two_before))
        })
        .sum::<u32>() as usize;
    let ends_in_break = matches!(measures, [.., a, b] if !in_stream(*a) && !in_stream(*b));
    count + usize::from(count != 0 && ends_in_break)
}

fn for_each_stream_segment(
    measures: &[u8],
    threshold: usize,
    mut visit: impl FnMut(StreamSegment),
) {
    assert!(
        measures.len() < StreamSegment::BREAK_FLAG as usize,
        "stream chart exceeds 31-bit measure indices"
    );
    let mut runs = StreamRuns::default();
    let mut index = 0;
    while index < measures.len() {
        if usize::from(measures[index]) >= threshold {
            runs.record(index, &mut visit);
            index += 1;
            if index < measures.len() && usize::from(measures[index]) >= threshold {
                index += 1;
                while index < measures.len() && usize::from(measures[index]) >= threshold {
                    index += 1;
                }
                runs.end = index;
            }
        }
        // The scan stopped at the first nonqualifying measure (or chart end).
        index += 1;
    }
    runs.finish(measures.len(), visit);
}

#[derive(Default)]
struct StreamRuns {
    start: Option<usize>,
    end: usize,
}

impl StreamRuns {
    fn record(&mut self, idx: usize, mut visit: impl FnMut(StreamSegment)) {
        match self.start {
            None => {
                if idx >= 2 {
                    visit(stream_segment(0, idx, true));
                }
                self.start = Some(idx);
                self.end = idx + 1;
            }
            Some(_) if idx == self.end => self.end += 1,
            Some(start) => {
                visit(stream_segment(start, self.end, false));
                if idx >= self.end + 2 {
                    visit(stream_segment(self.end, idx, true));
                }
                self.start = Some(idx);
                self.end = idx + 1;
            }
        }
    }

    fn finish(self, measure_count: usize, mut visit: impl FnMut(StreamSegment)) {
        let Some(start) = self.start else {
            return;
        };
        visit(stream_segment(start, self.end, false));
        if measure_count >= self.end + 2 {
            visit(stream_segment(self.end, measure_count, true));
        }
    }
}

fn stream_segment(start: usize, end: usize, is_break: bool) -> StreamSegment {
    debug_assert!(start < StreamSegment::BREAK_FLAG as usize);
    debug_assert!(end < StreamSegment::BREAK_FLAG as usize);
    StreamSegment {
        start_and_break: start as u32
            | if is_break {
                StreamSegment::BREAK_FLAG
            } else {
                0
            },
        end: end as u32,
    }
}

fn add_density_segment(
    segment: StreamSegment,
    multiplier: f32,
    total_stream: &mut f32,
    total_measures: &mut f32,
) {
    // The product is not negative, so truncating it rounds down. `floor` is a
    // library call on x86-64.
    let len = (segment.end().saturating_sub(segment.start())) as f32 * multiplier;
    let len = len as i64 as f32;
    if len <= 0.0 {
        return;
    }
    if !segment.is_break() {
        *total_stream += len;
    }
    *total_measures += len;
}

/// The share of the chart's scaled measures that are in streams.
fn zmod_stream_density(measures: &[u8], threshold: usize, multiplier: f32) -> f32 {
    let mut total_stream = 0.0_f32;
    let mut total_measures = 0.0_f32;
    for_each_stream_segment(measures, threshold, |segment| {
        add_density_segment(segment, multiplier, &mut total_stream, &mut total_measures);
    });
    if total_measures <= 0.0 {
        0.0
    } else {
        total_stream / total_measures
    }
}

/// The density threshold that counts as a stream, and its measure multiplier.
fn zmod_params(measures: &[u8], constant_bpm: bool) -> (usize, f32) {
    if constant_bpm {
        for (threshold, multiplier) in [(32, 2.0), (24, 1.5), (20, 1.25)] {
            if zmod_stream_density(measures, threshold, multiplier) >= 0.2 {
                return (threshold, multiplier);
            }
        }
    }
    (16, 1.0)
}

#[derive(Default)]
struct StreamTotals {
    total_stream: f32,
    total_break: f32,
    edge_break: f32,
    pending_break: f32,
    saw_stream: bool,
    last_stream: bool,
}

impl StreamTotals {
    fn record(&mut self, segment: StreamSegment) {
        let len = segment.end().saturating_sub(segment.start()) as f32;
        if len <= 0.0 {
            return;
        }
        if segment.is_break() {
            if self.saw_stream {
                self.pending_break = len;
            } else {
                self.edge_break += len;
            }
            self.last_stream = false;
            return;
        }

        if self.pending_break > 0.0 {
            self.total_break += self.pending_break;
            self.pending_break = 0.0;
        } else if self.last_stream {
            self.total_break += 1.0;
        }
        self.total_stream += len;
        self.saw_stream = true;
        self.last_stream = true;
    }

    fn finish(mut self, multiplier: f32) -> (f32, f32) {
        self.edge_break += self.pending_break;
        if self.total_stream + self.total_break < 10.0
            || self.total_stream + self.total_break < self.edge_break
        {
            self.total_break += self.edge_break;
        }
        (
            self.total_stream * multiplier,
            self.total_break * multiplier,
        )
    }
}

fn build_zmod_totals(
    measures: &[u8],
    threshold: usize,
    multiplier: f32,
) -> (Vec<StreamSegment>, f32, f32) {
    let mut totals = StreamTotals::default();
    let segments = collect_stream_segments(measures, threshold, |segment| totals.record(segment));
    let (total_stream, total_break) = totals.finish(multiplier);
    (segments, total_stream, total_break)
}

#[inline(always)]
#[must_use]
pub fn zmod_stream_totals_full_measures(
    measures: &[u8],
    constant_bpm: bool,
) -> (Vec<StreamSegment>, f32, f32) {
    let (threshold, multiplier) = zmod_params(measures, constant_bpm);
    build_zmod_totals(measures, threshold, multiplier)
}

/// The most measures that note data can hold. Every measure but the last ends
/// in a comma.
fn measure_capacity(data: &[u8]) -> usize {
    deadlib_text::bytes::count(b',', data) + 1
}

fn measure_densities_impl<const LANES: usize>(data: &[u8]) -> Vec<usize> {
    let mut densities = Vec::with_capacity(measure_capacity(data));
    for_each_measure_density::<LANES, false>(data, None, |density| {
        densities.push(density);
        true
    });
    densities
}

fn stream_measure_densities_impl<const LANES: usize>(data: &[u8]) -> Vec<u8> {
    let mut densities = Vec::with_capacity(measure_capacity(data));
    for_each_measure_density::<LANES, false>(data, Some(32), |density| {
        densities.push(density as u8);
        true
    });
    densities
}

fn stream_run_progress_impl<const LANES: usize>(
    data: &[u8],
    threshold: usize,
    current_measure: usize,
) -> Option<(usize, usize)> {
    let mut progress = StreamProgress::new(threshold, current_measure);
    // Run membership only needs to know whether each measure meets the threshold.
    for_each_measure_density::<LANES, true>(data, Some(threshold), |density| {
        progress.record(density)
    });
    progress.finish()
}

struct StreamProgress {
    threshold: usize,
    current: usize,
    index: usize,
    run_start: Option<usize>,
    result: Option<(usize, usize)>,
}

impl StreamProgress {
    const fn new(threshold: usize, current: usize) -> Self {
        Self {
            threshold,
            current,
            index: 0,
            run_start: None,
            result: None,
        }
    }

    fn record(&mut self, density: usize) -> bool {
        let index = self.index;
        self.index += 1;
        if density >= self.threshold {
            self.run_start.get_or_insert(index);
            return true;
        }

        let run_start = self.run_start.take();
        if index < self.current {
            return true;
        }
        if index == self.current {
            return false;
        }
        let Some(start) = run_start.filter(|start| self.current >= *start) else {
            return false;
        };
        self.result = Some((self.current - start + 1, index - start));
        false
    }

    fn finish(mut self) -> Option<(usize, usize)> {
        if self.result.is_none()
            && self.current < self.index
            && let Some(start) = self.run_start.take().filter(|start| self.current >= *start)
        {
            self.result = Some((self.current - start + 1, self.index - start));
        }
        self.result
    }
}

fn for_each_measure_density<const LANES: usize, const SKIP_CAPPED_ROWS: bool>(
    mut data: &[u8],
    cap: Option<usize>,
    mut visit: impl FnMut(usize) -> bool,
) {
    // Empty-subdivision reduction cannot remove a step: a nonzero off-grid row
    // prevents that reduction level. The reduced density is this direct count.
    let mut measure_steps = 0usize;
    while !data.is_empty() {
        if SKIP_CAPPED_ROWS && cap == Some(measure_steps) {
            data = next_measure_delimiter(data);
            if data.is_empty() {
                break;
            }
        }
        // Minimized charts consist of fixed-width rows and comma lines.
        #[cfg(target_arch = "x86_64")]
        {
            if let [b',', b'\n', rest @ ..] = data {
                data = rest;
                if !visit(std::mem::take(&mut measure_steps)) {
                    return;
                }
                continue;
            }
            if data.get(LANES) == Some(&b'\n') {
                let block = row_block::scan::<LANES>(data);
                if block.rows != 0 {
                    measure_steps += block.steps;
                    measure_steps = cap.map_or(measure_steps, |limit| measure_steps.min(limit));
                    data = &data[block.rows * (LANES + 1)..];
                    continue;
                }
            }
        }
        if data[0].is_ascii_whitespace() {
            data = skip_ws(data);
            continue;
        }
        // Minimized charts normally contain exactly one fixed-width row per line.
        if data.len() > LANES
            && (data[LANES] == b'\n' || data[LANES..].starts_with(b"\r\n"))
            && !row_contains_newline::<LANES>(&data[..LANES])
            && data[LANES - 1] != b'\r'
            && !matches!(data[0], b'/' | b',' | b';')
        {
            if SKIP_CAPPED_ROWS || cap.is_none_or(|limit| measure_steps < limit) {
                measure_steps += usize::from(density_row_has_step::<LANES>(data));
            }
            data = &data[LANES + 1 + usize::from(data[LANES] == b'\r')..];
            continue;
        }
        let (raw, rest) = data
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or((data, &[][..]), |end| (&data[..end], &data[end + 1..]));
        data = rest;
        let line = trim_cr(raw);
        if line.is_empty() || line[0] == b'/' {
            continue;
        }
        match line[0] {
            b',' => {
                if !visit(std::mem::take(&mut measure_steps)) {
                    return;
                }
            }
            b';' => {
                visit(measure_steps);
                return;
            }
            _ if line.len() >= LANES
                && (SKIP_CAPPED_ROWS || cap.is_none_or(|limit| measure_steps < limit)) =>
            {
                measure_steps += usize::from(density_row_has_step::<LANES>(line));
            }
            _ => {}
        }
    }
    visit(measure_steps);
}

#[cfg(target_arch = "x86_64")]
mod row_block {
    use std::arch::x86_64::{
        __m128i, _mm_cmpeq_epi8, _mm_cmplt_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128,
        _mm_set1_epi8,
    };

    const BLOCK: usize = 64;

    /// The leading plain rows of a block and how many of them have a step.
    pub struct RowBlock {
        pub rows: usize,
        pub steps: usize,
    }

    /// Scans up to 64 bytes of `LANES` cells and a newline per row. Stops at
    /// the first row with anything else, such as a comment or a carriage return.
    #[inline]
    pub fn scan<const LANES: usize>(data: &[u8]) -> RowBlock {
        const { assert!(LANES < 32) };
        let stride = LANES + 1;
        let rows_per_block = BLOCK / stride;
        let row_starts = const {
            let mut starts = 0_u64;
            let mut row = 0;
            while row < BLOCK / (LANES + 1) {
                starts |= 1 << (row * (LANES + 1));
                row += 1;
            }
            starts
        };
        let row_ends = row_starts << LANES;
        let padded;
        let block = if let Some(block) = data.first_chunk() {
            block
        } else {
            // The zero padding is not a row.
            let mut tail = [0; BLOCK];
            tail[..data.len()].copy_from_slice(data);
            padded = tail;
            &padded
        };
        // SAFETY: every x86-64 CPU supports SSE2.
        let masks = unsafe { classify(block) };

        // Bytes that end the run: a newline in a cell, or none after the cells.
        let used = row_ends | (row_ends - row_starts);
        let mismatch = ((masks.newline ^ row_ends) | (masks.special ^ row_ends)) & used;
        let rows = if mismatch == 0 {
            rows_per_block
        } else {
            mismatch.trailing_zeros() as usize / stride
        };

        // Gather each row's steps at its first bit.
        let mut steps = masks.step;
        let mut width = 1;
        while width * 2 <= LANES {
            steps |= steps >> width;
            width *= 2;
        }
        steps |= steps >> (LANES - width);
        // A block holds fewer than 64 bytes of rows, so the shift is in range.
        let scanned = (1_u64 << (rows * stride)) - 1;
        RowBlock {
            rows,
            steps: (steps & row_starts & scanned).count_ones() as usize,
        }
    }

    struct Masks {
        newline: u64,
        /// Cells that start a note.
        step: u64,
        /// Bytes that need the general parser, including newlines.
        special: u64,
    }

    #[inline]
    #[target_feature(enable = "sse2")]
    fn classify(block: &[u8; BLOCK]) -> Masks {
        let mut masks = Masks {
            newline: 0,
            step: 0,
            special: 0,
        };
        for (index, bytes) in block.as_chunks::<16>().0.iter().enumerate() {
            // SAFETY: the array is 16 readable bytes.
            let bytes = unsafe { _mm_loadu_si128(bytes.as_ptr().cast()) };
            let newline = equal(bytes, b'\n');
            let step = _mm_or_si128(
                equal(bytes, b'1'),
                _mm_or_si128(equal(bytes, b'2'), equal(bytes, b'4')),
            );
            // Whitespace, commas and slashes are below the digits. The signed
            // comparison adds every byte that is not ASCII.
            let special = _mm_or_si128(
                _mm_cmplt_epi8(bytes, _mm_set1_epi8(b'0' as i8)),
                equal(bytes, b';'),
            );
            let bits = |mask: __m128i| u64::from(_mm_movemask_epi8(mask) as u32) << (index * 16);
            masks.newline |= bits(newline);
            masks.step |= bits(step);
            masks.special |= bits(special);
        }
        masks
    }

    #[inline]
    #[target_feature(enable = "sse2")]
    fn equal(bytes: __m128i, byte: u8) -> __m128i {
        _mm_cmpeq_epi8(bytes, _mm_set1_epi8(byte as i8))
    }
}

fn next_measure_delimiter(mut data: &[u8]) -> &[u8] {
    while let Some(delimiter) = deadlib_text::bytes::find2(b',', b';', data) {
        let prefix = &data[..delimiter];
        let line_start = deadlib_text::bytes::rfind(b'\n', prefix).map_or(0, |newline| newline + 1);
        if prefix[line_start..].trim_ascii_start().is_empty() {
            return &data[delimiter..];
        }
        // A marker inside a comment or row cannot end the measure.
        let rest = &data[delimiter + 1..];
        let Some(newline) = deadlib_text::bytes::find(b'\n', rest) else {
            break;
        };
        data = &rest[newline + 1..];
    }
    &[]
}

#[inline]
fn row_contains_newline<const LANES: usize>(row: &[u8]) -> bool {
    if LANES <= 8 {
        return row.contains(&b'\n');
    }
    // The ten-lane row spans a word and two bytes. Test the word together
    // instead of making a separate byte-by-byte validation pass.
    // XOR makes newline bytes zero; subtraction exposes a zero byte's high bit.
    let word = u64::from_ne_bytes(row[..8].try_into().unwrap()) ^ 0x0a0a_0a0a_0a0a_0a0a;
    word.wrapping_sub(0x0101_0101_0101_0101) & !word & 0x8080_8080_8080_8080 != 0
        || row[8..].contains(&b'\n')
}

fn density_row_has_step<const LANES: usize>(line: &[u8]) -> bool {
    const IS_STEP: [bool; 256] = {
        let mut table = [false; 256];
        table[b'1' as usize] = true;
        table[b'2' as usize] = true;
        table[b'4' as usize] = true;
        table
    };
    line[..LANES].iter().any(|&byte| IS_STEP[byte as usize])
}

fn trim_cr(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

const fn skip_ws(mut line: &[u8]) -> &[u8] {
    while let [byte, rest @ ..] = line {
        if !byte.is_ascii_whitespace() {
            break;
        }
        line = rest;
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg_tuple(seg: &StreamSegment) -> (usize, usize, bool) {
        (seg.start() as usize, seg.end() as usize, seg.is_break())
    }

    fn note_data_from_densities<const LANES: usize>(densities: &[usize]) -> Vec<u8> {
        let mut data = Vec::new();
        for (measure, &density) in densities.iter().enumerate() {
            for row in 0..32 {
                let mut cells = [b'0'; LANES];
                if row < density {
                    cells[row % LANES] = b'1';
                }
                data.extend_from_slice(&cells);
                data.push(b'\n');
            }
            data.extend_from_slice(if measure + 1 == densities.len() {
                b";\n"
            } else {
                b",\n"
            });
        }
        data
    }

    #[test]
    fn stream_sequences_build_streams_and_breaks() {
        let segs = stream_sequences_threshold(&[0, 0, 16, 17, 0, 0, 18], 16);
        let tuples: Vec<_> = segs.iter().map(seg_tuple).collect();

        assert_eq!(
            tuples,
            vec![(0, 2, true), (2, 4, false), (4, 6, true), (6, 7, false)]
        );
    }

    #[test]
    fn stream_sequences_returns_empty_without_stream_measures() {
        assert!(stream_sequences_threshold(&[0, 1, 2, 3], 16).is_empty());
    }

    #[test]
    fn measure_densities_count_non_empty_note_rows() {
        let data = b"1000\n0100\n0000\n0010\n,\n0000\n0000\n0001\n0000\n;";

        assert_eq!(measure_densities(data, 4), vec![3, 1]);
    }

    #[test]
    fn measure_densities_reduce_empty_subdivisions() {
        let data = b"1000\n0000\n0100\n0000\n,\n0000\n0000\n0000\n0000\n;";

        assert_eq!(measure_densities(data, 4), vec![2, 0]);
    }

    #[test]
    fn measure_densities_support_eight_lanes() {
        let data = b"10000000\n00001000\n,\n00000000\n;";

        assert_eq!(measure_densities(data, 8), vec![2, 0]);
    }

    #[test]
    fn measure_densities_support_pump_lanes() {
        let single = b"00001\n10000\n,\n00000\n;";
        let double = b"0000100000\n0000000001\n,\n0000000000\n;";

        assert_eq!(measure_densities(single, 5), vec![2, 0]);
        assert_eq!(measure_densities(double, 10), vec![2, 0]);
    }

    #[test]
    fn stream_density_counts_pump_outer_lanes() {
        let mut single = b"00001\n".repeat(16);
        single.extend_from_slice(b";\n");
        let mut double = b"0000000001\n".repeat(16);
        double.extend_from_slice(b";\n");

        assert_eq!(stream_measure_densities(&single, 5), [16]);
        assert_eq!(stream_measure_densities(&double, 10), [16]);
    }

    #[test]
    fn measure_densities_counts_steps_without_row_scratch() {
        let data = b"  // ignored\r\n  1000\r\n0000\nM000\n2000\n3000\n4000\n,\n,\n0100\n";

        assert_eq!(measure_densities(data, 4), vec![3, 0, 1]);
    }

    #[test]
    fn compact_density_saturates_without_losing_stream_classification() {
        let mut data = b"1000\n".repeat(300);
        data.extend_from_slice(b";\n");

        let exact = measure_densities(&data, 4);
        let densities = stream_measure_densities(&data, 4);

        assert_eq!(exact, [300]);
        assert_eq!(densities, [32]);
        assert_eq!(stream_sequences_threshold(&densities, 32).len(), 1);
    }

    #[test]
    fn block_scan_matches_the_line_parser() {
        fn check<const LANES: usize>() {
            let mut state = 0x2545_f491_u32;
            let mut next = |limit: u32| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 8) % limit
            };
            for case in 0..120 {
                let mut plain = Vec::new();
                for _ in 0..next(6) {
                    let steps = next(5);
                    for _ in 0..next(70) {
                        for _ in 0..LANES {
                            plain.push(if next(5) < steps {
                                b"1234MKLF\xff:"[next(10) as usize]
                            } else {
                                b'0'
                            });
                        }
                        plain.push(b'\n');
                        match next(60) {
                            0 => plain.extend(b"// 1111 comment\n"),
                            1 => plain.push(b'\n'),
                            2 => plain.extend(b" \t"),
                            3 => plain.extend(b"1\n"),
                            4 => plain.extend(b"0000000000001\n"),
                            _ => {}
                        }
                    }
                    plain.extend(b",\n");
                }
                plain.truncate(plain.len() - next(plain.len() as u32 / 3 + 1) as usize);
                match next(4) {
                    0 => plain.extend(b"\n;\n1111111111\n"),
                    1 => {
                        // The end where a block would expect a row.
                        plain.push(b'\n');
                        for first in *b"0;1" {
                            plain.push(first);
                            plain.extend([b'1'; LANES].iter().skip(1));
                            plain.push(b'\n');
                        }
                    }
                    _ => {}
                }
                // Carriage returns take every row through the line parser.
                let lines: Vec<u8> = plain
                    .iter()
                    .flat_map(|&byte| [b'\r', byte].into_iter().skip(usize::from(byte != b'\n')))
                    .collect();
                let text = || String::from_utf8_lossy(&plain);
                assert_eq!(
                    measure_densities(&plain, LANES),
                    measure_densities(&lines, LANES),
                    "{LANES} lanes, case {case}: {}",
                    text()
                );
                let densities = stream_measure_densities(&plain, LANES);
                assert_eq!(
                    densities,
                    stream_measure_densities(&lines, LANES),
                    "{LANES} lanes, case {case}: {}",
                    text()
                );
                assert_eq!(densities.len(), measure_densities(&plain, LANES).len());
                for measure in 0..densities.len() + 1 {
                    for threshold in [0, 1, 16, 32] {
                        assert_eq!(
                            stream_run_progress(&plain, LANES, threshold, measure),
                            stream_run_progress(&lines, LANES, threshold, measure),
                            "{LANES} lanes, case {case}, measure {measure}: {}",
                            text()
                        );
                    }
                }
            }
        }
        check::<4>();
        check::<5>();
        check::<8>();
        check::<10>();
    }

    #[test]
    fn segment_count_matches_every_visit() {
        for len in 0..=12_u32 {
            for pattern in 0..1_u32 << len {
                let measures: Vec<u8> = (0..len)
                    .map(|index| if pattern >> index & 1 == 1 { 20 } else { 19 })
                    .collect();
                let mut visits = 0;
                for_each_stream_segment(&measures, 20, |_| visits += 1);
                // A chart without a stream has no segments.
                assert_eq!(count_stream_segments(&measures, 20), visits, "{measures:?}");
                let segments = stream_sequences_threshold(&measures, 20);
                assert_eq!((segments.len(), segments.capacity()), (visits, visits));
            }
        }
        assert_eq!(count_stream_segments(&[255, 255], 256), 0);
        assert_eq!(count_stream_segments(&[0, 0, 0], 0), 1);
    }

    #[test]
    fn stream_segments_pack_break_state_into_start_index() {
        let stream = StreamSegment::new(7, 12, false);
        let gap = StreamSegment::new(12, 16, true);

        assert_eq!(std::mem::size_of::<StreamSegment>(), 8);
        assert_eq!(
            (stream.start(), stream.end(), stream.is_break()),
            (7, 12, false)
        );
        assert_eq!((gap.start(), gap.end(), gap.is_break()), (12, 16, true));
    }

    #[test]
    fn stream_run_progress_matches_materialized_segments() {
        let densities = [0, 16, 17, 32, 0, 20, 0, 16, 16];
        let data = note_data_from_densities::<4>(&densities);
        let expected = [
            None,
            Some((1, 3)),
            Some((2, 3)),
            Some((3, 3)),
            None,
            Some((1, 1)),
            None,
            Some((1, 2)),
            Some((2, 2)),
            None,
        ];
        for (current, expected) in expected.into_iter().enumerate() {
            assert_eq!(stream_run_progress(&data, 4, 16, current), expected);
        }

        let eight_lane_data = note_data_from_densities::<8>(&densities);
        assert_eq!(
            stream_run_progress(&eight_lane_data, 8, 16, 2),
            Some((2, 3))
        );

        let five_lane_data = note_data_from_densities::<5>(&densities);
        let ten_lane_data = note_data_from_densities::<10>(&densities);
        assert_eq!(stream_run_progress(&five_lane_data, 5, 16, 2), Some((2, 3)));
        assert_eq!(stream_run_progress(&ten_lane_data, 10, 16, 2), Some((2, 3)));
    }

    #[test]
    fn zmod_stream_totals_include_edge_break_for_short_charts() {
        let (_segs, total_stream, total_break) =
            zmod_stream_totals_full_measures(&[0, 0, 16, 17, 0, 0], false);

        assert_eq!(total_stream, 2.0);
        assert_eq!(total_break, 4.0);
    }

    #[test]
    fn zmod_constant_bpm_uses_high_density_multiplier() {
        let measures = [32u8; 8];
        let (_segs, total_stream, total_break) = zmod_stream_totals_full_measures(&measures, true);

        assert_eq!(total_stream, 16.0);
        assert_eq!(total_break, 0.0);
    }
}

#[cfg(test)]
#[path = "stream_perf.rs"]
mod stream_perf;
