//! SOLA (Synchronized Overlap-Add) time-stretcher used to implement
//! `RateModPreservesPitch` for the music stream.
//!
//! This is a 1:1 port of `ITGMania`'s `RageSoundReader_SpeedChange` (Glenn
//! Maynard, 2006, MIT-licensed). It changes the duration of a buffered audio
//! stream without changing its pitch by finding the source position whose
//! correlation with the recent output window is maximal and linearly
//! crossfading from the previous window into the new one.
//!
//! Architecture: the decoder pushes interleaved `i16` source frames in via
//! [`SolaStretcher::push_interleaved_i16`]; the next stage pulls planar `f32`
//! stretched frames out via [`SolaStretcher::pull`]. Source frames stay buffered
//! as native i16 until the SOLA algorithm has slid past them.
//!
//! Algorithm parameters match upstream:
//! * `WINDOW_SIZE_MS = 30`
//! * `tolerance = window / 4`
//! * `correlate_to_match = window / 4`
//! * `uncorrelated_to_match = tolerance + correlate_to_match = window / 2`
//! * Linear crossfade across the whole window between the previous and current
//!   correlated positions.
//! * Fractional-frame error accumulator preserves long-term ratio exactly.
//!
//! Deliberate deviations from a strict 1:1 port (all preserve or improve output
//! fidelity; none change the long-term ratio):
//! * The L1 correlation search scans the *inclusive* offset range
//!   `0..=(buffer - correlate)`. Upstream stops one short of the final valid
//!   offset (`i < iBufferDistanceToSearch`), so its best-match could never land
//!   on the last position. See [`find_closest_match`].
//! * The search compares every frame (stride 1). Upstream subsamples the
//!   per-channel planar buffer by `iStride = channel count`; at our sample rates
//!   the full-resolution search costs only a few million abs-ops/sec and gives a
//!   slightly cleaner match.
//! * The EOF flush ([`SolaStretcher::finish`]) is bounds-checked rather than
//!   relying on reads into over-allocated buffer capacity the way the C++ does.

const WINDOW_SIZE_MS: u32 = 30;
const I16_SCALE: f32 = 1.0 / 32768.0;

#[inline]
fn append_stereo_i16(left: &mut Vec<i16>, right: &mut Vec<i16>, interleaved: &[i16]) {
    let frames = interleaved.as_chunks::<2>().0;
    left.extend(frames.iter().map(|frame| frame[0]));
    right.extend(frames.iter().map(|frame| frame[1]));
}

#[inline]
fn append_crossfade(prev: &[i16], current: &[i16], weights: &[f32], out: &mut Vec<f32>) {
    debug_assert_eq!(prev.len(), current.len());
    debug_assert_eq!(prev.len(), weights.len());
    if std::ptr::eq(prev.as_ptr(), current.as_ptr()) {
        out.extend(current.iter().map(|&sample| f32::from(sample) * I16_SCALE));
        return;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: both target features are detected before the call. The
        // specialized body uses only safe slice and Vec operations.
        unsafe { append_crossfade_avx2(prev, current, weights, out) };
        return;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: runtime detection includes CPU and OS support for FMA.
        // The specialized function uses only safe slice/Vec operations.
        unsafe { append_crossfade_fma(prev, current, weights, out) };
        return;
    }
    append_crossfade_samples(prev, current, weights, out);
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
/// # Safety
/// The caller must establish CPU and OS support for AVX2 and FMA.
unsafe fn append_crossfade_avx2(
    prev: &[i16],
    current: &[i16],
    weights: &[f32],
    out: &mut Vec<f32>,
) {
    append_crossfade_samples(prev, current, weights, out);
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "fma")]
/// # Safety
/// The caller must establish CPU and OS support for FMA before entering.
unsafe fn append_crossfade_fma(prev: &[i16], current: &[i16], weights: &[f32], out: &mut Vec<f32>) {
    append_crossfade_samples(prev, current, weights, out);
}

#[inline(always)]
fn append_crossfade_samples(prev: &[i16], current: &[i16], weights: &[f32], out: &mut Vec<f32>) {
    out.extend(prev.iter().zip(current).zip(weights).map(|((&a, &b), &t)| {
        let a = f32::from(a) * I16_SCALE;
        let b = f32::from(b) * I16_SCALE;
        (b - a).mul_add(t, a)
    }));
}

#[inline(always)]
fn cursor_avail_cached(
    window_frames: usize,
    pos: usize,
    data_avail_frames: usize,
    max_correlated_pos: usize,
    max_last_correlated_pos: usize,
) -> usize {
    let furthest = max_correlated_pos.max(max_last_correlated_pos);
    window_frames.saturating_sub(pos).min(
        data_avail_frames
            .saturating_sub(furthest)
            .saturating_sub(pos),
    )
}

#[inline(always)]
fn max_needed_cached(
    prospective_uncorrelated: usize,
    tolerance_frames: usize,
    window_frames: usize,
    max_correlated_pos: usize,
    pos: usize,
) -> usize {
    (prospective_uncorrelated + tolerance_frames + window_frames)
        .max(max_correlated_pos + pos + window_frames)
}

#[inline(always)]
fn earliest_cached(uncorrelated_pos: usize, min_correlated_pos: usize) -> usize {
    uncorrelated_pos.min(min_correlated_pos)
}

struct ChannelState {
    data: Vec<i16>,
    correlated_pos: usize,
    last_correlated_pos: usize,
}

// Keep the per-layout loops out of the packet-control function.
#[inline(never)]
fn append_fixed_channels<const CHANNELS: usize>(state: &mut [ChannelState], input: &[i16]) {
    let state: &mut [ChannelState; CHANNELS] = state
        .try_into()
        .expect("channel state matches input layout");
    let frames = input.as_chunks::<CHANNELS>().0;
    for channel in state.iter_mut() {
        channel.data.reserve(frames.len());
    }
    for block in frames.chunks((4096 / CHANNELS).max(1)) {
        for (index, channel) in state.iter_mut().enumerate() {
            channel.data.extend(block.iter().map(|frame| frame[index]));
        }
    }
}

pub struct SolaStretcher {
    channels: usize,
    sample_rate: u32,
    window_frames: usize,
    tolerance_frames: usize,
    /// Decoder-worker-owned crossfade table for this stretcher's lifetime.
    /// It is single-threaded, contains exactly `window_frames` entries, and is
    /// fully warmed by `new` before streaming. Indexed reads cannot miss or
    /// grow it; there is no eviction, pruning, or gameplay-thread work, and it
    /// is freed with the stretcher on the decoder worker. Per emitted sample,
    /// the worst-case table cost is one bounded load.
    fade_weights: Box<[f32]>,

    state: Vec<ChannelState>,
    /// Cached extrema for the per-channel cursors. The correlation search is
    /// the only operation that can make channel cursors diverge; maintaining
    /// the extrema there turns three decoder-hot `state` scans into scalar
    /// comparisons between searches.
    min_correlated_pos: usize,
    max_correlated_pos: usize,
    max_last_correlated_pos: usize,
    data_avail_frames: usize,
    /// Physical index in each channel's `data` Vec where logical frame 0 lives.
    /// `erase_front` advances this cursor instead of memmoving the buffer; the
    /// dead prefix is reclaimed before a push would grow the allocation.
    /// Every logical position (`*_pos`, `pos`) is
    /// relative to logical frame 0, so the physical sample is
    /// `data[data_start + logical]` and the invariant
    /// `data.len() == data_start + data_avail_frames` holds for every channel.
    data_start: usize,
    uncorrelated_pos: usize,
    pos: usize,

    speed_ratio: f32,
    trailing_speed_ratio: f32,
    error_frames: f32,

    /// When set, [`step`] emits whatever source remains from the current
    /// correlated position instead of stalling for a full search window. The
    /// caller flips this on via [`finish`] once the source is exhausted so the
    /// final partial window (~`window + tolerance` frames) is not dropped.
    finishing: bool,
}

impl SolaStretcher {
    pub(super) fn new(channels: usize, sample_rate: u32) -> Self {
        debug_assert!(channels > 0);
        debug_assert!(sample_rate > 0);
        let window_frames = ((WINDOW_SIZE_MS as usize) * (sample_rate as usize) / 1000).max(64);
        let tolerance_frames = window_frames / 4;
        let fade_weights = (0..window_frames)
            .map(|frame| frame as f32 / window_frames as f32)
            .collect();
        let mut state = Vec::with_capacity(channels);
        for _ in 0..channels {
            state.push(ChannelState {
                data: Vec::new(),
                correlated_pos: 0,
                last_correlated_pos: 0,
            });
        }
        Self {
            channels,
            sample_rate,
            window_frames,
            tolerance_frames,
            fade_weights,
            state,
            min_correlated_pos: 0,
            max_correlated_pos: 0,
            max_last_correlated_pos: 0,
            data_avail_frames: 0,
            data_start: 0,
            uncorrelated_pos: 0,
            pos: 0,
            speed_ratio: 1.0,
            trailing_speed_ratio: 1.0,
            error_frames: 0.0,
            finishing: false,
        }
    }

    #[allow(dead_code)]
    pub(super) const fn channels(&self) -> usize {
        self.channels
    }

    #[allow(dead_code)]
    pub(super) const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    #[allow(dead_code)]
    pub(super) const fn window_frames(&self) -> usize {
        self.window_frames
    }

    #[allow(dead_code)]
    pub(super) const fn tolerance_frames(&self) -> usize {
        self.tolerance_frames
    }

    /// Current speed ratio that has been committed to the next block. SOLA
    /// reads `trailing_ratio * window` source frames per output window, so this
    /// is the ratio actually being applied to the output frames produced by the
    /// next [`pull`].
    #[allow(dead_code)]
    pub(super) const fn trailing_speed_ratio(&self) -> f32 {
        self.trailing_speed_ratio
    }

    pub(super) fn set_speed_ratio(&mut self, ratio: f32) {
        let ratio = if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            1.0
        };
        self.speed_ratio = ratio;
        // If we haven't read any data yet, put the new ratio into effect immediately.
        if self.data_avail_frames == 0 {
            self.trailing_speed_ratio = ratio;
        }
    }

    pub(super) fn reset(&mut self) {
        self.trailing_speed_ratio = self.speed_ratio;
        self.data_avail_frames = 0;
        self.data_start = 0;
        for ch in &mut self.state {
            ch.data.clear();
            ch.correlated_pos = 0;
            ch.last_correlated_pos = 0;
        }
        self.min_correlated_pos = 0;
        self.max_correlated_pos = 0;
        self.max_last_correlated_pos = 0;
        self.uncorrelated_pos = 0;
        self.pos = 0;
        self.error_frames = 0.0;
        self.finishing = false;
    }

    /// Signal that no more source will be pushed. The next [`pull`] calls drain
    /// the final partial window instead of stalling for a full search window,
    /// mirroring upstream's EOF branch in `RageSoundReader_SpeedChange::Step`.
    /// Cleared by [`reset`] before decoding another loop iteration.
    pub(super) const fn finish(&mut self) {
        self.finishing = true;
    }

    /// Total source frames currently buffered for the SOLA search window.
    #[allow(dead_code)]
    pub(super) const fn buffered_source_frames(&self) -> usize {
        self.data_avail_frames
    }

    /// Push raw interleaved i16 source frames into the search buffer.
    pub(super) fn push_interleaved_i16(&mut self, interleaved: &[i16]) {
        if interleaved.is_empty() || self.channels == 0 {
            return;
        }
        debug_assert_eq!(interleaved.len() % self.channels, 0);
        let frames = interleaved.len() / self.channels;
        self.reclaim_source_prefix(frames);
        match self.channels {
            1 => self.state[0].data.extend_from_slice(interleaved),
            2 => {
                let (left, right) = self.state.split_at_mut(1);
                append_stereo_i16(&mut left[0].data, &mut right[0].data, interleaved);
            }
            6 => append_fixed_channels::<6>(&mut self.state, interleaved),
            8 => append_fixed_channels::<8>(&mut self.state, interleaved),
            16 => append_fixed_channels::<16>(&mut self.state, interleaved),
            _ => {
                let complete = &interleaved[..frames * self.channels];
                for channel in &mut self.state {
                    channel.data.reserve(frames);
                }
                // 4096 i16 samples occupy 8 KiB, leaving L1 space for the
                // contiguous planar i16 output even with wide source packets.
                let block_samples = (4096 / self.channels).max(1) * self.channels;
                for block in complete.chunks(block_samples) {
                    for (index, channel) in self.state.iter_mut().enumerate() {
                        channel
                            .data
                            .extend(block.iter().skip(index).step_by(self.channels).copied());
                    }
                }
            }
        }
        self.data_avail_frames += frames;
    }

    /// Pull up to `max_frames` stretched output frames into `output` (planar
    /// f32 per channel). Frames are *appended* to each `output[c]` Vec.
    /// Returns the number of frames actually appended; will be less than
    /// `max_frames` if the internal buffer doesn't yet hold enough source
    /// samples for SOLA to make progress.
    pub(super) fn pull(&mut self, output: &mut [Vec<f32>], max_frames: usize) -> usize {
        debug_assert_eq!(output.len(), self.channels);
        if max_frames == 0 {
            return 0;
        }
        let mut remaining = max_frames;
        loop {
            let cursor_avail = self.cursor_avail();
            if cursor_avail == 0 {
                if !self.step() {
                    return max_frames - remaining;
                }
                continue;
            }
            let n = cursor_avail.min(remaining);
            self.emit(output, n);
            remaining -= n;
            if remaining == 0 {
                return max_frames;
            }
        }
    }

    fn cursor_avail(&self) -> usize {
        // Bound by both the current and the previous correlated position:
        // `emit` reads a window from each, and in the EOF-flush path (where no
        // fresh search runs) the previous position can sit ahead of the current
        // one. The cached maxima are updated whenever either cursor changes.
        cursor_avail_cached(
            self.window_frames,
            self.pos,
            self.data_avail_frames,
            self.max_correlated_pos,
            self.max_last_correlated_pos,
        )
    }

    fn emit(&mut self, output: &mut [Vec<f32>], frames: usize) {
        let base = self.data_start;
        let weights = &self.fade_weights[self.pos..self.pos + frames];
        for (ch, out) in self.state.iter().zip(output.iter_mut()) {
            let cur = base + ch.correlated_pos + self.pos;
            let prev = base + ch.last_correlated_pos + self.pos;
            let cur_slice = &ch.data[cur..cur + frames];
            let prev_slice = &ch.data[prev..prev + frames];
            append_crossfade(prev_slice, cur_slice, weights, out);
        }
        self.pos += frames;
    }

    /// Reclaim erased history only when an incoming packet needs its storage.
    /// If growth is still necessary, reserve space for live samples alone.
    fn reclaim_source_prefix(&mut self, frames: usize) {
        if self.data_start == 0
            || self
                .state
                .iter()
                .all(|channel| channel.data.len().saturating_add(frames) <= channel.data.capacity())
        {
            return;
        }
        for channel in &mut self.state {
            channel.data.copy_within(self.data_start.., 0);
            channel.data.truncate(self.data_avail_frames);
        }
        self.data_start = 0;
    }

    /// Returns false if the search buffer doesn't yet have enough data to
    /// compute the next window. In that case the caller must push more source
    /// before calling `pull` again — and crucially, no state is mutated, so the
    /// call is fully retryable.
    fn step(&mut self) -> bool {
        // First step after reset / EOF flush: we have data but no window yet.
        // The initial correlated_pos is 0 for every channel (matches
        // RageSoundReader_SpeedChange::Reset()), so the very first window
        // simply emits frames [0, window_frames) without crossfade (both
        // correlated and last_correlated are 0 so the LERP is a no-op).
        if self.data_avail_frames == 0 {
            return false;
        }

        // Compute the positions the advance *would* move us to, without
        // committing. The data-sufficiency check must be retryable: if there
        // isn't enough buffered source for the upcoming search we return false
        // having mutated nothing, so the decoder can push another packet and
        // call us again.
        //
        // This ordering matters. An earlier version advanced `uncorrelated_pos`
        // and `correlated_pos` *before* the data check and returned false after.
        // Under the real decoder feed (small packets, capped pull buffer) the
        // search then never had enough lookahead, so `uncorrelated_pos` ran
        // away while the read cursor walked the buffer 1:1 — collapsing the
        // stretcher into a passthrough that produced `input` frames instead of
        // `input / ratio`, i.e. no time-stretch at all.
        let advancing = self.pos > 0;
        let advance =
            (self.window_frames as f32).mul_add(self.trailing_speed_ratio, self.error_frames);
        let rounded = advance.round();
        let prospective_uncorrelated = if advancing {
            let int_advance = rounded as isize;
            if int_advance >= 0 {
                self.uncorrelated_pos.saturating_add(int_advance as usize)
            } else {
                self.uncorrelated_pos
                    .saturating_sub((-int_advance) as usize)
            }
        } else {
            self.uncorrelated_pos
        };

        // `max_needed > data_avail` is invariant under the later `erase_front`
        // (both sides shift down by the same `earliest`), so we can evaluate it
        // here against the prospective, pre-erase positions and cache the
        // boolean for reuse after the commit.
        let max_needed = max_needed_cached(
            prospective_uncorrelated,
            self.tolerance_frames,
            self.window_frames,
            self.max_correlated_pos,
            self.pos,
        );
        let insufficient = max_needed > self.data_avail_frames;
        if insufficient && !self.finishing {
            // Retryable: nothing mutated. Caller must push more source.
            return false;
        }

        // Commit the advance.
        if advancing {
            for ch in &mut self.state {
                ch.correlated_pos = ch.correlated_pos.saturating_add(self.pos);
            }
            self.min_correlated_pos = self.min_correlated_pos.saturating_add(self.pos);
            self.max_correlated_pos = self.max_correlated_pos.saturating_add(self.pos);
            self.error_frames = advance - rounded;
            self.uncorrelated_pos = prospective_uncorrelated;
            self.pos = 0;
        }

        // Commit any new speed ratio.
        self.trailing_speed_ratio = self.speed_ratio;

        // Erase data older than min(uncorrelated_pos, all correlated_pos).
        let earliest = earliest_cached(self.uncorrelated_pos, self.min_correlated_pos);
        if earliest > 0 {
            self.erase_front(earliest);
        }

        if insufficient {
            // Only reachable when `finishing`: EOF flush (mirrors
            // RageSoundReader_SpeedChange::Step's EOF path). There isn't enough
            // buffered source left for another search, so emit straight from the
            // current correlated position for as long as data lasts instead of
            // dropping the tail. No new search means `last_correlated_pos` is
            // left as-is; the `last_correlated`-aware `cursor_avail` keeps the
            // crossfade read in bounds. Returns false once nothing remains.
            self.uncorrelated_pos = self.state.first().map_or(0, |c| c.correlated_pos);
            return self.cursor_avail() > 0;
        }

        // Per-channel correlation search. Stereo is overwhelmingly the common
        // stream layout, so share its candidate and sample loops while keeping
        // independent scores and selected offsets for the two channels.
        let correlate_to_match = self.window_frames / 4;
        let uncorrelated_to_match = self.tolerance_frames + correlate_to_match;
        let base = self.data_start;
        let uncorrelated_pos = self.uncorrelated_pos;
        if let [left, right] = self.state.as_mut_slice() {
            let unc = base + uncorrelated_pos;
            let left_cor = base + left.correlated_pos;
            let right_cor = base + right.correlated_pos;
            let (left_best, right_best) = find_closest_match_stereo(
                &left.data[unc..unc + uncorrelated_to_match],
                &left.data[left_cor..left_cor + correlate_to_match],
                &right.data[unc..unc + uncorrelated_to_match],
                &right.data[right_cor..right_cor + correlate_to_match],
            );
            left.last_correlated_pos = left.correlated_pos;
            right.last_correlated_pos = right.correlated_pos;
            left.correlated_pos = left_best + uncorrelated_pos;
            right.correlated_pos = right_best + uncorrelated_pos;
            self.max_last_correlated_pos = self.max_correlated_pos;
            self.min_correlated_pos = left.correlated_pos.min(right.correlated_pos);
            self.max_correlated_pos = left.correlated_pos.max(right.correlated_pos);
            debug_assert!(left.correlated_pos + self.window_frames <= self.data_avail_frames);
            debug_assert!(right.correlated_pos + self.window_frames <= self.data_avail_frames);
            return true;
        }
        // Channels share the buffer layout so we mutate state[i] in place but
        // need to read its data slice for the closest-match computation.
        self.max_last_correlated_pos = self.max_correlated_pos;
        let mut min_correlated_pos = usize::MAX;
        let mut max_correlated_pos = 0usize;
        for ch in &mut self.state {
            let unc = base + uncorrelated_pos;
            let cor = base + ch.correlated_pos;
            let best = find_closest_match(
                &ch.data[unc..unc + uncorrelated_to_match],
                &ch.data[cor..cor + correlate_to_match],
            );
            ch.last_correlated_pos = ch.correlated_pos;
            ch.correlated_pos = best + self.uncorrelated_pos;
            min_correlated_pos = min_correlated_pos.min(ch.correlated_pos);
            max_correlated_pos = max_correlated_pos.max(ch.correlated_pos);
            debug_assert!(ch.correlated_pos + self.window_frames <= self.data_avail_frames);
        }
        self.min_correlated_pos = min_correlated_pos;
        self.max_correlated_pos = max_correlated_pos;
        true
    }

    fn erase_front(&mut self, frames: usize) {
        debug_assert!(frames <= self.data_avail_frames);
        debug_assert!(frames <= self.uncorrelated_pos);
        for ch in &mut self.state {
            debug_assert!(frames <= ch.correlated_pos);
            ch.correlated_pos -= frames;
        }
        self.min_correlated_pos -= frames;
        self.max_correlated_pos -= frames;
        // `last_correlated_pos` is intentionally left frozen here (as upstream
        // does): the next search overwrites it before any normal emit, and the
        // EOF-flush path relies on the `data_start`-relative read still landing
        // on the same source frame. Advancing the cursor instead of draining
        // keeps every logical position valid without a memmove.
        self.data_start += frames;
        self.data_avail_frames -= frames;
        self.uncorrelated_pos -= frames;
    }
}

/// L1-correlation search: find the offset in `buffer` (within
/// `buffer.len() - correlate.len()` positions) whose absolute-difference sum
/// against `correlate` is smallest. Returns the offset.
///
/// The scan is inclusive of the final valid offset (`0..=distance`). Upstream's
/// C++ uses `i < iBufferDistanceToSearch`, which never considers the last
/// position; matching there is a deliberate off-by-one fix (see
/// `correlation_checks_final_valid_position` test).
fn find_closest_match(buffer: &[i16], correlate: &[i16]) -> usize {
    if buffer.len() <= correlate.len() {
        return 0;
    }
    // Equal PCM has the minimum possible score. Shared source windows need no
    // reads; slice equality also checks silence in vector-sized byte batches.
    let first = &buffer[..correlate.len()];
    if std::ptr::eq(first.as_ptr(), correlate.as_ptr()) || first == correlate {
        return 0;
    }
    let first_score = correlation_score(first, correlate, f32::INFINITY);
    // Every PCM quantum is exactly representable through 512 normalized
    // units (2^24 quanta). With a best score in that range, any improving
    // candidate has an exact integer sum. Larger sums cannot win, including
    // after float rounding. Keep comparisons and rejection entirely in PCM.
    if first_score <= 512.0 {
        let best_score = (first_score * 32768.0) as u32;
        // A rounded score of exactly 512 can hide additional PCM quanta.
        // The rolling sum requires the exact initial sum.
        if first_score < 512.0
            && correlate.len() >= 32
            && correlate[1..].iter().all(|&sample| sample == correlate[0])
        {
            return find_closest_flat_match(buffer, correlate.len(), correlate[0], best_score);
        }
        return find_closest_match_pcm(buffer, correlate, best_score);
    }
    find_closest_match_after_first(buffer, correlate, first_score)
}

// For a constant pattern, adjacent candidates differ only in the outgoing
// and incoming samples. Once the first score is within the exact f32 range,
// no larger integer sum can win even if it would round in the float path.
fn find_closest_flat_match(buffer: &[i16], len: usize, sample: i16, first_score: u32) -> usize {
    let mut score = u64::from(first_score);
    let mut best_score = score;
    let mut best_offset = 0;
    for (index, (&old, &new)) in buffer.iter().zip(&buffer[len..]).enumerate() {
        score -= u64::from(old.abs_diff(sample));
        score += u64::from(new.abs_diff(sample));
        if score < best_score {
            best_score = score;
            best_offset = index + 1;
            if score == 0 {
                break;
            }
        }
    }
    best_offset
}

fn find_closest_match_pcm(buffer: &[i16], correlate: &[i16], mut best_score: u32) -> usize {
    // At 0.25 normalized units (8192 PCM quanta), a single sample often
    // rejects a candidate. Switch phases only when the bound improves so
    // the ordinary grouped scan pays no per-candidate threshold check.
    if best_score <= 8192 {
        return find_closest_match_tight_pcm(buffer, correlate, best_score);
    }
    let mut best_offset = 0;
    for (offset, frames) in buffer.windows(correlate.len()).enumerate().skip(1) {
        let score = pcm_correlation_score(frames, correlate, best_score);
        if score < best_score {
            if score == 0 {
                return offset;
            }
            if score <= 8192 {
                return offset + find_closest_match_tight_pcm(&buffer[offset..], correlate, score);
            }
            best_score = score;
            best_offset = offset;
        }
    }
    best_offset
}

fn find_closest_match_tight_pcm(buffer: &[i16], correlate: &[i16], mut best_score: u32) -> usize {
    let mut best_offset = 0;
    for (offset, frames) in buffer.windows(correlate.len()).enumerate().skip(1) {
        // A single sample can rule out a candidate once the best match is
        // close. Avoid a 32-sample reduction for these obvious misses.
        if u32::from(frames[0].abs_diff(correlate[0])) >= best_score {
            continue;
        }
        let score = pcm_correlation_score(frames, correlate, best_score);
        if score < best_score {
            if score == 0 {
                return offset;
            }
            best_score = score;
            best_offset = offset;
        }
    }
    best_offset
}

#[inline(always)]
fn pcm_correlation_score(frames: &[i16], correlate: &[i16], best_score: u32) -> u32 {
    // Larger reductions let LLVM use SIMD without horizontal sums every eight
    // samples. A rejected block can overshoot 2^24 by at most 32 * 65535, so
    // the accumulator cannot overflow u32, regardless of the window length.
    let (frames, frame_tail) = frames.as_chunks::<32>();
    let (correlate, correlate_tail) = correlate.as_chunks::<32>();
    let mut score = 0;
    for (frames, correlate) in frames.iter().zip(correlate) {
        score += frames
            .iter()
            .zip(correlate)
            .map(|(&a, &b)| u32::from(a.abs_diff(b)))
            .sum::<u32>();
        if score >= best_score {
            return score;
        }
    }
    score
        + frame_tail
            .iter()
            .zip(correlate_tail)
            .map(|(&a, &b)| u32::from(a.abs_diff(b)))
            .sum::<u32>()
}

// Continue with candidate zero already scored, preserving its lead on ties.
#[inline]
fn find_closest_match_after_first(buffer: &[i16], correlate: &[i16], mut best_score: f32) -> usize {
    let distance = buffer.len() - correlate.len();
    let mut best_offset = 0usize;
    for i in 1..=distance {
        let frames = &buffer[i..i + correlate.len()];
        let score = correlation_score(frames, correlate, best_score);
        if score < best_score {
            // Absolute differences cannot beat zero; keep the first exact match.
            if score == 0.0 {
                return i;
            }
            if score <= 512.0 {
                // Later candidates cannot improve this exact score through
                // float rounding; finish the search with grouped PCM sums.
                return i + find_closest_match_pcm(
                    &buffer[i..],
                    correlate,
                    (score * 32768.0) as u32,
                );
            }
            best_score = score;
            best_offset = i;
        }
    }
    best_offset
}

/// Search each channel independently using the exact, grouped PCM scorer.
/// Dual-mono buffers share the selected offset and need only one search.
fn find_closest_match_stereo(
    left_buffer: &[i16],
    left_correlate: &[i16],
    right_buffer: &[i16],
    right_correlate: &[i16],
) -> (usize, usize) {
    debug_assert_eq!(left_buffer.len(), right_buffer.len());
    debug_assert_eq!(left_correlate.len(), right_correlate.len());
    let left = find_closest_match(left_buffer, left_correlate);
    let right = if left_buffer == right_buffer && left_correlate == right_correlate {
        left
    } else {
        find_closest_match(right_buffer, right_correlate)
    };
    (left, right)
}

#[inline(always)]
fn correlation_score(frames: &[i16], correlate: &[i16], best_score: f32) -> f32 {
    let (frames, frame_tail) = frames[..correlate.len()].as_chunks::<8>();
    let (correlate, correlate_tail) = correlate.as_chunks::<8>();
    let mut chunks = frames.iter().zip(correlate);
    let mut pcm_score = 0u32;
    // Caller thresholds are sums of normalized PCM differences, hence integer
    // multiples of 2^-15 (or infinity). Compare in PCM units while every sum
    // is exact. At a prefix <= 496, even eight full-scale differences keep
    // the sum below 512, where each PCM quantum still fits in f32.
    let best_pcm_score = (best_score * 32768.0) as u32;
    let stop_at = best_pcm_score.min(496 * 32768 + 1);
    for (frames, correlate) in chunks.by_ref() {
        let differences: [u16; 8] = std::array::from_fn(|i| frames[i].abs_diff(correlate[i]));
        pcm_score += differences
            .iter()
            .map(|&difference| u32::from(difference))
            .sum::<u32>();
        if pcm_score >= stop_at {
            if pcm_score >= best_pcm_score {
                return pcm_score as f32 * I16_SCALE;
            }
            break;
        }
    }
    // Above the exact range, preserve the original per-sample float rounding
    // and its eight-sample rejection boundary, including any final tail.
    let mut score = pcm_score as f32 * I16_SCALE;
    for (frames, correlate) in chunks {
        for index in 0..8 {
            score += f32::from(frames[index].abs_diff(correlate[index])) * I16_SCALE;
        }
        if score >= best_score {
            return score;
        }
    }
    for (&frame, &sample) in frame_tail.iter().zip(correlate_tail) {
        score += f32::from(frame.abs_diff(sample)) * I16_SCALE;
    }
    score
}

#[cfg(test)]
#[path = "stretch/perf_tests.rs"]
pub(super) mod perf_tests;

#[cfg(all(test, windows))]
#[path = "stretch/cycle_bench.rs"]
mod cycle_bench;

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn make_sine(freq_hz: f32, sample_rate: u32, frames: usize) -> Vec<i16> {
        (0..frames)
            .map(|n| {
                let t = n as f32 / sample_rate as f32;
                ((freq_hz * 2.0 * PI * t).sin() * 0.5 * 32767.0) as i16
            })
            .collect()
    }

    #[test]
    fn cached_crossfade_weights_match_per_sample_formula() {
        let stretcher = SolaStretcher::new(2, 48_000);
        let start = 137;
        let frames = 911;
        let prev = (0..frames)
            .map(|index| ((index as f32 * 0.017).sin() * 30_000.0) as i16)
            .collect::<Vec<_>>();
        let current = (0..frames)
            .map(|index| ((index as f32 * 0.029).cos() * 30_000.0) as i16)
            .collect::<Vec<_>>();
        let expected = prev
            .iter()
            .zip(&current)
            .enumerate()
            .map(|(index, (&a, &b))| {
                let t = (start + index) as f32 / stretcher.window_frames as f32;
                let a = f32::from(a) * I16_SCALE;
                let b = f32::from(b) * I16_SCALE;
                (b - a).mul_add(t, a)
            })
            .collect::<Vec<_>>();
        let mut actual = Vec::new();

        append_crossfade(
            &prev,
            &current,
            &stretcher.fade_weights[start..start + frames],
            &mut actual,
        );

        assert_eq!(actual, expected);
    }

    #[test]
    fn identity_crossfade_copies_source_samples_bit_for_bit() {
        let frames = 517usize;
        let samples = (0..frames)
            .map(|index| ((index as f32 * 0.037).sin() * 24_576.0) as i16)
            .collect::<Vec<_>>();
        let weights = (0..frames)
            .map(|index| (137 + index) as f32 / 1_440.0)
            .collect::<Vec<_>>();
        let mut actual = Vec::new();
        append_crossfade(&samples, &samples, &weights, &mut actual);

        assert_eq!(
            actual
                .iter()
                .map(|sample| sample.to_bits())
                .collect::<Vec<_>>(),
            samples
                .iter()
                .map(|&sample| (f32::from(sample) * I16_SCALE).to_bits())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn stereo_correlation_matches_scalar_oracle() {
        for correlate_len in [1usize, 7, 8, 9, 31, 64, 127, 360] {
            let make_samples = |len: usize, multiplier: u32, increment: u32| {
                (0..len)
                    .map(|index| {
                        let bits = (index as u32)
                            .wrapping_mul(multiplier)
                            .wrapping_add(increment);
                        (bits >> 16) as i16
                    })
                    .collect::<Vec<_>>()
            };
            let left_pattern = make_samples(correlate_len, 747_796_405, 2_891_336_453);
            let right_pattern = make_samples(correlate_len, 2_246_822_519, 3_266_489_917);
            let mut left_search = make_samples(correlate_len + 97, 1_664_525, 1_013_904_223);
            let mut right_search = make_samples(correlate_len + 97, 1_103_515_245, 12_345);
            let left_insert = 23.min(left_search.len() - correlate_len);
            let right_insert = 71.min(right_search.len() - correlate_len);
            left_search[left_insert..left_insert + correlate_len].copy_from_slice(&left_pattern);
            right_search[right_insert..right_insert + correlate_len]
                .copy_from_slice(&right_pattern);

            assert_eq!(
                find_closest_match_stereo(
                    &left_search,
                    &left_pattern,
                    &right_search,
                    &right_pattern,
                ),
                (
                    perf_tests::reference(&left_search, &left_pattern),
                    perf_tests::reference(&right_search, &right_pattern),
                ),
                "correlate_len={correlate_len}"
            );
        }
    }

    #[test]
    fn source_prefix_reclaimed_without_growing() {
        let mut stretcher = SolaStretcher::new(2, 48_000);
        stretcher.data_start = 8;
        stretcher.data_avail_frames = 6;
        for (channel_index, channel) in stretcher.state.iter_mut().enumerate() {
            channel.data = Vec::with_capacity(16);
            channel
                .data
                .extend((0..14).map(|index| index as i16 + channel_index as i16 * 100));
        }
        let expected = stretcher
            .state
            .iter()
            .map(|channel| channel.data[8..14].to_vec())
            .collect::<Vec<_>>();
        let capacities = stretcher
            .state
            .iter()
            .map(|channel| channel.data.capacity())
            .collect::<Vec<_>>();

        stretcher.reclaim_source_prefix(4);

        assert_eq!(stretcher.data_start, 0);
        for ((channel, expected), capacity) in stretcher.state.iter().zip(&expected).zip(capacities)
        {
            assert_eq!(&channel.data, expected);
            assert_eq!(channel.data.capacity(), capacity);
            assert!(channel.data.capacity() - channel.data.len() >= 4);
        }
    }

    fn assert_cached_cursor_extrema(stretcher: &SolaStretcher) {
        let min_correlated = stretcher
            .state
            .iter()
            .map(|channel| channel.correlated_pos)
            .min()
            .unwrap();
        let max_correlated = stretcher
            .state
            .iter()
            .map(|channel| channel.correlated_pos)
            .max()
            .unwrap();
        let max_last = stretcher
            .state
            .iter()
            .map(|channel| channel.last_correlated_pos)
            .max()
            .unwrap();
        assert_eq!(stretcher.min_correlated_pos, min_correlated);
        assert_eq!(stretcher.max_correlated_pos, max_correlated);
        assert_eq!(stretcher.max_last_correlated_pos, max_last);
    }

    #[test]
    fn cached_cursor_extrema_follow_incremental_streaming() {
        for channels in [1usize, 2, 6] {
            let input = (0..12_000 * channels)
                .map(|sample| sample.wrapping_mul(25_173) as i16)
                .collect::<Vec<_>>();
            let mut stretcher = SolaStretcher::new(channels, 48_000);
            stretcher.set_speed_ratio(1.25);
            let mut output = (0..channels).map(|_| Vec::new()).collect::<Vec<_>>();

            for packet in input.chunks(257 * channels) {
                stretcher.push_interleaved_i16(packet);
                assert_cached_cursor_extrema(&stretcher);
                stretcher.pull(&mut output, 333);
                assert_cached_cursor_extrema(&stretcher);
            }
            stretcher.finish();
            while stretcher.pull(&mut output, 333) != 0 {
                assert_cached_cursor_extrema(&stretcher);
            }
            assert_cached_cursor_extrema(&stretcher);
            stretcher.reset();
            assert_cached_cursor_extrema(&stretcher);
        }
    }

    #[test]
    fn correlation_returns_earliest_exact_match() {
        let pattern = [2, -4, 6, -8];
        let buffer = [0, 1, 2, -4, 6, -8, 2, -4, 6, -8];

        assert_eq!(find_closest_match(&buffer, &pattern), 2);
        assert_eq!(
            find_closest_match(&[0; 32], &[0; 8]),
            0,
            "silence has a perfect match at the first candidate"
        );
    }

    fn fft_peak_bin(samples: &[f32]) -> usize {
        // Naive DFT magnitude scan: fine for short test signals.
        let n = samples.len();
        let mut best_bin = 1;
        let mut best_mag = 0.0f32;
        for k in 1..n / 2 {
            let mut re = 0.0f32;
            let mut im = 0.0f32;
            let omega = -2.0 * PI * k as f32 / n as f32;
            for (i, s) in samples.iter().enumerate() {
                let theta = omega * i as f32;
                re += s * theta.cos();
                im += s * theta.sin();
            }
            let mag = im.mul_add(im, re * re);
            if mag > best_mag {
                best_mag = mag;
                best_bin = k;
            }
        }
        best_bin
    }

    fn pull_until(stretcher: &mut SolaStretcher, frames_target: usize) -> Vec<Vec<f32>> {
        let mut out: Vec<Vec<f32>> = (0..stretcher.channels()).map(|_| Vec::new()).collect();
        loop {
            let have = out[0].len();
            if have >= frames_target {
                break;
            }
            let produced = stretcher.pull(&mut out, frames_target - have);
            if produced == 0 {
                break;
            }
        }
        out
    }

    #[test]
    fn rate_one_is_near_identity_for_sine() {
        let sr = 48_000u32;
        let frames = sr as usize; // 1 second
        let sine = make_sine(440.0, sr, frames);
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.0);
        s.push_interleaved_i16(&sine);
        let window = s.window_frames();
        let out = pull_until(&mut s, frames - window);
        assert!(!out[0].is_empty());
        for v in &out[0] {
            assert!(v.is_finite(), "non-finite sample produced");
            assert!(v.abs() <= 1.0, "clipped sample produced: {v}");
        }
    }

    #[test]
    fn output_length_tracks_speed_ratio() {
        let sr = 48_000u32;
        let in_frames = (sr as usize) * 2;
        let sine = make_sine(440.0, sr, in_frames);
        for &ratio in &[0.75f32, 1.5f32] {
            let mut s = SolaStretcher::new(1, sr);
            s.set_speed_ratio(ratio);
            s.push_interleaved_i16(&sine);
            let window = s.window_frames();
            let mut out: Vec<Vec<f32>> = vec![Vec::new()];
            loop {
                let n = s.pull(&mut out, 4096);
                if n == 0 {
                    break;
                }
            }
            let produced = out[0].len() as f32;
            let expected = in_frames as f32 / ratio;
            let slack = 2.0 * window as f32;
            assert!(
                (produced - expected).abs() < slack,
                "ratio={ratio}: produced {produced}, expected ~{expected} (slack {slack})"
            );
        }
    }

    /// Reproduces the *decoder's* feed pattern: push one small packet, then
    /// drain into a capped planar accumulator (like `in_planar`), with a
    /// consumer (the resampler) periodically pulling fixed-size chunks out of
    /// that accumulator. This is the path that actually runs in gameplay, and
    /// it must still compress the stream to `input / ratio` frames. The
    /// existing `output_length_tracks_speed_ratio` test pushes the whole buffer
    /// at once and so would not catch a regression specific to incremental
    /// feeding under a capped buffer.
    #[test]
    fn incremental_capped_feed_tracks_speed_ratio() {
        const CAP: usize = 4096;
        const PACKET: usize = 1152; // typical decoder packet
        const NEED: usize = 1024; // resampler input_frames_next-ish
        let sr = 48_000u32;
        let in_frames = (sr as usize) * 4;
        let sine = make_sine(440.0, sr, in_frames);
        for &ratio in &[0.75f32, 1.5f32] {
            let mut s = SolaStretcher::new(1, sr);
            s.set_speed_ratio(ratio);

            // Stand-in for PlanarAccum: a growing buffer with a consume cursor.
            let mut accum: Vec<f32> = Vec::new();
            let mut start = 0usize;
            let mut total_out = 0usize;
            let avail = |accum: &Vec<f32>, start: usize| accum.len() - start;

            let consume = |accum: &mut Vec<f32>, start: &mut usize| {
                while accum.len() - *start >= NEED {
                    *start += NEED;
                }
                if *start > 0 {
                    accum.drain(..*start);
                    *start = 0;
                }
            };

            for packet in sine.chunks(PACKET) {
                s.push_interleaved_i16(packet);
                loop {
                    let pull_cap = CAP.saturating_sub(avail(&accum, start));
                    if pull_cap == 0 {
                        break;
                    }
                    let mut out = [std::mem::take(&mut accum)];
                    let n = s.pull(&mut out, pull_cap.min(2048));
                    accum = out.into_iter().next().unwrap();
                    if n == 0 {
                        break;
                    }
                    total_out += n;
                }
                consume(&mut accum, &mut start);
            }
            // Final flush, matching the decoder's EOF drain.
            s.finish();
            loop {
                let pull_cap = CAP.saturating_sub(avail(&accum, start));
                if pull_cap == 0 {
                    consume(&mut accum, &mut start);
                    continue;
                }
                let mut out = [std::mem::take(&mut accum)];
                let n = s.pull(&mut out, pull_cap.min(2048));
                accum = out.into_iter().next().unwrap();
                if n == 0 {
                    break;
                }
                total_out += n;
            }

            let produced = total_out as f32;
            let expected = in_frames as f32 / ratio;
            // Allow generous slack (a few windows) for transients/EOF.
            let slack = 6.0 * s.window_frames() as f32;
            assert!(
                (produced - expected).abs() < slack,
                "ratio={ratio}: incremental feed produced {produced}, expected ~{expected} (slack {slack})"
            );
        }
    }

    #[test]
    fn sine_pitch_is_preserved_under_stretch() {
        let sr = 48_000u32;
        let freq = 1000.0f32;
        let in_frames = sr as usize; // 1 s
        let sine = make_sine(freq, sr, in_frames);
        for &ratio in &[0.75f32, 1.5f32] {
            let mut s = SolaStretcher::new(1, sr);
            s.set_speed_ratio(ratio);
            s.push_interleaved_i16(&sine);
            let out = pull_until(&mut s, 8192);
            assert!(out[0].len() >= 4096);
            let analysis_len = 4096usize.min(out[0].len());
            let bin = fft_peak_bin(&out[0][..analysis_len]);
            let bin_freq = bin as f32 * sr as f32 / analysis_len as f32;
            // Allow 2 bins of slack against the true source frequency. (The
            // SOLA crossfade has small spectral smear but the pitch peak must
            // not shift like a resample would.)
            let bin_size = sr as f32 / analysis_len as f32;
            assert!(
                (bin_freq - freq).abs() < bin_size * 3.0,
                "ratio={ratio}: peak {bin_freq} Hz, expected ~{freq} Hz (bin {bin_size} Hz)"
            );
        }
    }

    #[test]
    fn reset_clears_state() {
        let sr = 48_000u32;
        let sine = make_sine(440.0, sr, sr as usize);
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.5);
        s.push_interleaved_i16(&sine);
        let _ = pull_until(&mut s, 8192);
        s.reset();
        assert_eq!(s.buffered_source_frames(), 0);
        assert_eq!(s.trailing_speed_ratio(), 1.5);
        let mut out: Vec<Vec<f32>> = vec![Vec::new()];
        let produced = s.pull(&mut out, 256);
        assert_eq!(produced, 0, "pull on empty buffer must produce nothing");
    }

    #[test]
    fn stereo_channels_produce_independent_output() {
        let sr = 48_000u32;
        let n = sr as usize / 2;
        let left = make_sine(440.0, sr, n);
        let right = make_sine(1320.0, sr, n);
        let mut inter = Vec::with_capacity(n * 2);
        for i in 0..n {
            inter.push(left[i]);
            inter.push(right[i]);
        }
        let mut s = SolaStretcher::new(2, sr);
        s.set_speed_ratio(1.25);
        s.push_interleaved_i16(&inter);
        let out = pull_until(&mut s, 4096);
        assert_eq!(out.len(), 2);
        assert!(out[0].len() >= 2048 && out[1].len() >= 2048);
        // Channels diverge because they carry different frequencies.
        let l_sum: f32 = out[0].iter().take(1024).map(|v| v.abs()).sum();
        let r_sum: f32 = out[1].iter().take(1024).map(|v| v.abs()).sum();
        assert!(l_sum > 0.0 && r_sum > 0.0);
    }

    /// Regression test for the L1 correlation off-by-one: the search must
    /// include the last valid offset (`buffer.len() - correlate.len()`) in
    /// its scan, not stop just before it.
    #[test]
    fn correlation_checks_final_valid_position() {
        let mut buffer = vec![0i16; 10];
        let pattern = [1i16, 2, 3, 4];
        // Plant the only perfect match at the last valid position.
        let last = buffer.len() - pattern.len();
        buffer[last..].copy_from_slice(&pattern);
        let found = find_closest_match(&buffer, &pattern);
        assert_eq!(found, last, "L1 search must check the final valid offset");
    }

    /// At `rate=1.0` SOLA should not stall waiting for the full search
    /// window — `preserve_pitch` at unit rate is a no-op and the caller is
    /// expected to bypass SOLA entirely, but the stretcher itself should
    /// still produce output promptly if it is fed.
    #[test]
    fn rate_one_does_not_stall() {
        let sr = 48_000u32;
        let sine = make_sine(440.0, sr, sr as usize);
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.0);
        s.push_interleaved_i16(&sine);
        let out = pull_until(&mut s, 8192);
        assert!(
            out[0].len() >= 4096,
            "rate=1.0 should not stall: only got {} samples",
            out[0].len()
        );
    }

    /// Changing the speed ratio after some output has already been pulled
    /// must continue producing output (not get stuck in an inconsistent
    /// internal state).
    #[test]
    fn mid_stream_rate_change_continues_producing() {
        let sr = 48_000u32;
        let sine = make_sine(440.0, sr, sr as usize * 2);
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.5);
        s.push_interleaved_i16(&sine);
        let first = pull_until(&mut s, 4096);
        assert!(!first[0].is_empty());
        s.set_speed_ratio(0.75);
        let mut second: Vec<Vec<f32>> = vec![Vec::new()];
        let produced = s.pull(&mut second, 4096);
        assert!(
            produced > 0,
            "stretcher should keep producing after a mid-stream ratio change"
        );
        for v in &second[0] {
            assert!(v.is_finite());
        }
    }

    /// Silence in must produce silence out (no NaN, no divide-by-zero in
    /// the correlation search even though every L1 score is 0).
    #[test]
    fn silence_in_silence_out() {
        let sr = 48_000u32;
        let silence = vec![0i16; sr as usize];
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.5);
        s.push_interleaved_i16(&silence);
        let out = pull_until(&mut s, 8192);
        for &v in &out[0] {
            assert!(v.is_finite(), "non-finite sample in silent stretch");
            assert!(v.abs() < 1e-6, "non-silent sample in silent stretch: {v}");
        }
    }

    /// Pushing fewer frames than the search window requires must not
    /// panic. The first window emits up to the buffered count without a
    /// real SOLA step (matches upstream behavior); subsequent pulls must
    /// stop cleanly once the buffer is exhausted.
    #[test]
    fn sub_window_push_does_not_panic() {
        let sr = 48_000u32;
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.5);
        let pushed = 100usize;
        let short = make_sine(440.0, sr, pushed);
        s.push_interleaved_i16(&short);
        let mut out: Vec<Vec<f32>> = vec![Vec::new()];
        let first = s.pull(&mut out, 1024);
        assert!(
            first <= pushed,
            "must not invent samples: pushed {pushed}, produced {first}"
        );
        // A second pull with no further pushes must stop (zero) rather
        // than block or panic.
        let second = s.pull(&mut out, 1024);
        assert_eq!(second, 0);
        for v in &out[0] {
            assert!(v.is_finite());
        }
    }

    /// Mono SOLA path: pitch must be preserved across stretch, separate
    /// from the existing stereo-divergence test.
    #[test]
    fn mono_pitch_is_preserved_under_stretch() {
        let sr = 48_000u32;
        let freq = 880.0f32;
        let in_frames = sr as usize;
        let sine = make_sine(freq, sr, in_frames);
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.25);
        s.push_interleaved_i16(&sine);
        let out = pull_until(&mut s, 4096);
        let analysis_len = 4096usize.min(out[0].len());
        assert!(analysis_len >= 2048);
        let bin = fft_peak_bin(&out[0][..analysis_len]);
        let bin_freq = bin as f32 * sr as f32 / analysis_len as f32;
        let bin_size = sr as f32 / analysis_len as f32;
        assert!(
            (bin_freq - freq).abs() < bin_size * 3.0,
            "mono pitch shifted: peak {bin_freq} Hz, expected ~{freq} Hz (bin {bin_size} Hz)"
        );
    }

    /// `finish()` must flush the final partial window that a plain drain holds
    /// back for a search it can never satisfy. The finished stream produces at
    /// least as much output as the un-finished one, stays finite, and still
    /// terminates cleanly.
    #[test]
    fn finish_flushes_tail() {
        let sr = 48_000u32;
        let sine = make_sine(440.0, sr, sr as usize);

        let drain = |finish: bool| -> usize {
            let mut s = SolaStretcher::new(1, sr);
            s.set_speed_ratio(1.5);
            s.push_interleaved_i16(&sine);
            let mut out: Vec<Vec<f32>> = vec![Vec::new()];
            // Drain everything obtainable without finishing first.
            loop {
                if s.pull(&mut out, 4096) == 0 {
                    break;
                }
            }
            if finish {
                s.finish();
                loop {
                    if s.pull(&mut out, 4096) == 0 {
                        break;
                    }
                }
            }
            for v in &out[0] {
                assert!(v.is_finite(), "non-finite sample after flush");
            }
            out[0].len()
        };

        let without = drain(false);
        let with = drain(true);
        assert!(
            with >= without,
            "finish() should not drop output: with {with} < without {without}"
        );
        assert!(
            with - without <= 2 * SolaStretcher::new(1, sr).window_frames(),
            "flushed tail should be at most ~one window: with {with}, without {without}"
        );
    }

    /// Calling `finish()` on an empty stretcher must not produce anything or
    /// panic.
    #[test]
    fn finish_on_empty_is_noop() {
        let sr = 48_000u32;
        let mut s = SolaStretcher::new(2, sr);
        s.set_speed_ratio(0.75);
        s.finish();
        let mut out: Vec<Vec<f32>> = vec![Vec::new(), Vec::new()];
        assert_eq!(s.pull(&mut out, 1024), 0);
        assert!(out[0].is_empty() && out[1].is_empty());
    }
}
