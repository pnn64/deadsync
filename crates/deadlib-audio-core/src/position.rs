use crate::MusicMapSeg;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering, fence};

pub const MUSIC_POS_MAP_BACKLOG_FRAMES: i64 = 80_000;
const NANOS_PER_SECOND: f64 = 1_000_000_000.0;
// Bound inferred two-anchor slopes around the nominal sample rate (±2,000 ppm).
// Real crystal drift is well within this band, while noisy latency-estimate
// refreshes (such as PulseAudio timing updates) cannot amplify into large jumps.
const MAX_ANCHOR_PAIR_RATE_DEVIATION: f64 = 0.002;

#[inline(always)]
#[must_use]
pub fn music_nanos_from_seconds(seconds: f64) -> i64 {
    if !seconds.is_finite() {
        return 0;
    }
    (seconds * NANOS_PER_SECOND).round() as i64
}

#[inline(always)]
#[must_use]
pub fn normalized_music_rate(rate: f32) -> f32 {
    if rate.is_finite() && rate > 0.0 {
        rate
    } else {
        1.0
    }
}

#[inline(always)]
#[must_use]
pub fn fallback_music_position(stream_seconds: f64, cut_start_sec: f64, rate: f32) -> (f64, f32) {
    let rate = normalized_music_rate(rate);
    let stream_seconds = if stream_seconds.is_finite() {
        stream_seconds.max(0.0)
    } else {
        0.0
    };
    let cut_start_sec = if cut_start_sec.is_finite() {
        cut_start_sec
    } else {
        0.0
    };
    (cut_start_sec + stream_seconds * f64::from(rate), rate)
}

#[inline(always)]
#[must_use]
pub fn music_clock_seed_enabled(cut_start_sec: f64) -> bool {
    cut_start_sec.is_finite() && cut_start_sec != 0.0
}

#[derive(Clone, Copy, Debug)]
pub struct MusicStreamClockSnapshot {
    pub stream_seconds: f32,
    /// Authoritative music position, converted directly from f64 seconds.
    pub music_nanos: i64,
    pub music_seconds_per_second: f32,
    pub has_music_mapping: bool,
    /// Native monotonic host nanoseconds at which this music position is valid.
    pub valid_at_host_nanos: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CallbackClockWindow {
    pub total_frames: u64,
    pub last_nanos: u64,
    pub last_base_frames: u64,
    pub last_callback_frames: u64,
    /// The latest anchor derives from a current device-position observation.
    /// Use that observation's nominal slope instead of older buffer estimates.
    pub device_correlated: bool,
    pub prev_nanos: u64,
    pub prev_base_frames: u64,
    pub prev_callback_frames: u64,
}

#[repr(align(64))]
struct CallbackClockLines {
    seq: AtomicU64,
    total_frames: AtomicU64,
    // Stored as native monotonic host nanos + 1; 0 means "no callback yet".
    last_elapsed_nanos: AtomicU64,
    last_base_frames: AtomicU64,
    last_callback_frames: AtomicU64,
    last_device_correlated: AtomicBool,
    prev_elapsed_nanos: AtomicU64,
    prev_base_frames: AtomicU64,
    prev_callback_frames: AtomicU64,
    diag_last_nanos: AtomicU64,
    diag_last_gap_ns: AtomicU64,
}

impl CallbackClockLines {
    const fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            total_frames: AtomicU64::new(0),
            last_elapsed_nanos: AtomicU64::new(0),
            last_base_frames: AtomicU64::new(0),
            last_callback_frames: AtomicU64::new(0),
            last_device_correlated: AtomicBool::new(false),
            prev_elapsed_nanos: AtomicU64::new(0),
            prev_base_frames: AtomicU64::new(0),
            prev_callback_frames: AtomicU64::new(0),
            diag_last_nanos: AtomicU64::new(0),
            diag_last_gap_ns: AtomicU64::new(0),
        }
    }
}

// Track lifecycle packed into one atomic word:
//   bit 0: active
//   bit 1: has_started
//   bit 2: starting (in-progress start-frame publication)
//   bits 3..64: monotonic epoch incremented on every activate/stop/reset
// Packing prevents mark_music_track_started() from racing with a concurrent
// reset_music_stream_clock_state() / activate_music_track().
const TRACK_FLAG_ACTIVE: u64 = 1 << 0;
const TRACK_FLAG_STARTED: u64 = 1 << 1;
const TRACK_FLAG_STARTING: u64 = 1 << 2;
const TRACK_EPOCH_STEP: u64 = 1 << 3;
const TRACK_EPOCH_MASK: u64 = !(TRACK_FLAG_ACTIVE | TRACK_FLAG_STARTED | TRACK_FLAG_STARTING);

// Global playback position tracking for the current music stream.
// All counters are in device frames, not interleaved samples.
static MUSIC_TRACK_START_FRAME: AtomicU64 = AtomicU64::new(0);
static MUSIC_TRACK_STATE: AtomicU64 = AtomicU64::new(0);
// Song-time fallback for the current/pending music stream. The precise
// packet map is published by the audio callback, but gameplay can query the
// clock before the first mapped packet has been consumed.
static MUSIC_CLOCK_SEEDED: AtomicBool = AtomicBool::new(false);
static MUSIC_CLOCK_CUT_START_BITS: AtomicU64 = AtomicU64::new(0.0f64.to_bits());
static MUSIC_CLOCK_RATE_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
// Per-play monotonic id used to associate asynchronous ReplayGain results
// with the track that requested them.
static MUSIC_TRACK_ID: AtomicU64 = AtomicU64::new(0);
// Target linear gain for the music stream. The mixer interpolates its
// current gain toward this value, so cache-miss to cache-hit ReplayGain
// transitions do not produce an audible step.
static MUSIC_TARGET_GAIN_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
// Generation counter incremented whenever a track boundary should snap the
// mixer's interpolated gain to its target instantly.
static MUSIC_GAIN_SNAP_GEN: AtomicU64 = AtomicU64::new(0);
static MUSIC_MAP_GEN: AtomicU64 = AtomicU64::new(1);

// Cache-line-isolated RT-written audio callback clock window so main-thread
// writes to music controls never false-share the audio callback's seqlock.
static CALLBACK_CLOCK: CallbackClockLines = CallbackClockLines::new();

#[inline(always)]
pub fn seed_music_stream_clock(cut_start_sec: f64, rate: f32) {
    MUSIC_CLOCK_CUT_START_BITS.store(cut_start_sec.to_bits(), Ordering::Relaxed);
    MUSIC_CLOCK_RATE_BITS.store(normalized_music_rate(rate).to_bits(), Ordering::Relaxed);
    MUSIC_CLOCK_SEEDED.store(music_clock_seed_enabled(cut_start_sec), Ordering::Release);
}

#[inline(always)]
pub fn clear_music_stream_clock_seed() {
    MUSIC_CLOCK_CUT_START_BITS.store(0.0f64.to_bits(), Ordering::Relaxed);
    MUSIC_CLOCK_RATE_BITS.store(1.0f32.to_bits(), Ordering::Relaxed);
    MUSIC_CLOCK_SEEDED.store(false, Ordering::Release);
}

#[inline(always)]
pub fn set_music_clock_rate(rate: f32) {
    MUSIC_CLOCK_RATE_BITS.store(normalized_music_rate(rate).to_bits(), Ordering::Relaxed);
}

#[inline(always)]
pub fn seeded_music_position(stream_seconds: f64) -> Option<(f64, f32)> {
    if !MUSIC_CLOCK_SEEDED.load(Ordering::Acquire) {
        return None;
    }
    let cut_start_sec = f64::from_bits(MUSIC_CLOCK_CUT_START_BITS.load(Ordering::Relaxed));
    let rate = f32::from_bits(MUSIC_CLOCK_RATE_BITS.load(Ordering::Relaxed));
    Some(fallback_music_position(stream_seconds, cut_start_sec, rate))
}

#[inline(always)]
fn transition_music_track_state(flags: u64) {
    let mut cur = MUSIC_TRACK_STATE.load(Ordering::Relaxed);
    loop {
        let next = ((cur & TRACK_EPOCH_MASK).wrapping_add(TRACK_EPOCH_STEP)) | flags;
        match MUSIC_TRACK_STATE.compare_exchange_weak(
            cur,
            next,
            Ordering::Release,
            Ordering::Relaxed,
        ) {
            Ok(_) => return,
            Err(observed) => cur = observed,
        }
    }
}

#[inline(always)]
pub fn reset_music_stream_clock_state() {
    let total = CALLBACK_CLOCK.total_frames.load(Ordering::Acquire);
    MUSIC_TRACK_START_FRAME.store(total, Ordering::Release);
    transition_music_track_state(0);
    clear_music_stream_clock_seed();
}

#[inline(always)]
pub fn activate_music_track() {
    transition_music_track_state(TRACK_FLAG_ACTIVE);
}

#[inline(always)]
pub fn stop_music_track() {
    transition_music_track_state(0);
}

#[inline(always)]
pub fn mark_music_track_started(total_before: u64) {
    let state = MUSIC_TRACK_STATE.load(Ordering::Acquire);
    if (state & TRACK_FLAG_ACTIVE) == 0 || (state & (TRACK_FLAG_STARTED | TRACK_FLAG_STARTING)) != 0
    {
        return;
    }
    let starting = state | TRACK_FLAG_STARTING;
    if MUSIC_TRACK_STATE
        .compare_exchange(state, starting, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    MUSIC_TRACK_START_FRAME.store(total_before, Ordering::Release);
    let started = (state & TRACK_EPOCH_MASK) | TRACK_FLAG_ACTIVE | TRACK_FLAG_STARTED;
    let _ = MUSIC_TRACK_STATE.compare_exchange(
        starting,
        started,
        Ordering::Release,
        Ordering::Relaxed,
    );
}

#[inline(always)]
pub fn music_track_active() -> bool {
    (MUSIC_TRACK_STATE.load(Ordering::Acquire) & TRACK_FLAG_ACTIVE) != 0
}

#[inline(always)]
pub fn music_track_active_relaxed() -> bool {
    (MUSIC_TRACK_STATE.load(Ordering::Relaxed) & TRACK_FLAG_ACTIVE) != 0
}

#[inline(always)]
pub fn music_track_has_started() -> bool {
    (MUSIC_TRACK_STATE.load(Ordering::Acquire) & TRACK_FLAG_STARTED) != 0
}

#[inline(always)]
pub fn music_track_start_frame() -> u64 {
    MUSIC_TRACK_START_FRAME.load(Ordering::Acquire)
}

#[inline(always)]
pub fn music_total_frames() -> u64 {
    CALLBACK_CLOCK.total_frames.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn next_music_track_id() -> u64 {
    MUSIC_TRACK_ID
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1)
}

#[inline(always)]
pub fn active_music_track_id() -> u64 {
    MUSIC_TRACK_ID.load(Ordering::Acquire)
}

#[inline(always)]
pub fn set_music_target_gain(gain: f32) {
    let gain = if gain.is_finite() && gain > 0.0 {
        gain
    } else {
        1.0
    };
    MUSIC_TARGET_GAIN_BITS.store(gain.to_bits(), Ordering::Relaxed);
}

#[inline(always)]
pub fn reset_music_target_gain() {
    MUSIC_TARGET_GAIN_BITS.store(1.0f32.to_bits(), Ordering::Relaxed);
}

#[inline(always)]
pub fn music_target_gain() -> f32 {
    f32::from_bits(MUSIC_TARGET_GAIN_BITS.load(Ordering::Relaxed))
}

#[inline(always)]
pub fn snap_music_gain_generation() {
    MUSIC_GAIN_SNAP_GEN.fetch_add(1, Ordering::Release);
}

#[inline(always)]
pub fn music_gain_snap_generation() -> u64 {
    MUSIC_GAIN_SNAP_GEN.load(Ordering::Acquire)
}

#[inline(always)]
pub fn bump_music_map_generation() -> u64 {
    MUSIC_MAP_GEN
        .fetch_add(1, Ordering::Release)
        .wrapping_add(1)
}

#[inline(always)]
pub fn music_map_generation() -> u64 {
    MUSIC_MAP_GEN.load(Ordering::Acquire)
}

#[inline(always)]
pub fn timing_diag_last_callback_gap_ns() -> u64 {
    CALLBACK_CLOCK.diag_last_gap_ns.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn note_timing_diag_callback_gap(anchor_nanos: u64) -> Option<u64> {
    if anchor_nanos == 0 {
        return None;
    }
    let prev_nanos = CALLBACK_CLOCK.diag_last_nanos.load(Ordering::Relaxed);
    CALLBACK_CLOCK
        .diag_last_nanos
        .store(anchor_nanos, Ordering::Relaxed);
    if prev_nanos == 0 || anchor_nanos < prev_nanos {
        return None;
    }
    let gap_ns = anchor_nanos - prev_nanos;
    CALLBACK_CLOCK
        .diag_last_gap_ns
        .store(gap_ns, Ordering::Relaxed);
    Some(gap_ns)
}

#[inline(always)]
fn begin_callback_clock_write() -> u64 {
    let seq = CALLBACK_CLOCK.seq.load(Ordering::Relaxed);
    CALLBACK_CLOCK
        .seq
        .store(seq.wrapping_add(1), Ordering::Relaxed);
    // Pair with the reader's acquire fence through the relaxed payload stores.
    // A reader that sees a new payload must also see the odd/new sequence.
    fence(Ordering::Release);
    seq
}

#[inline(always)]
fn end_callback_clock_write(seq_before: u64) {
    CALLBACK_CLOCK
        .seq
        .store(seq_before.wrapping_add(2), Ordering::Release);
}

#[inline(always)]
pub fn publish_callback_window_start_nanos(total_before: u64, anchor_nanos: u64) {
    publish_callback_window_start_nanos_with_device_clock(total_before, anchor_nanos, false);
}

#[inline(always)]
pub fn publish_callback_window_start_nanos_with_device_clock(
    total_before: u64,
    anchor_nanos: u64,
    device_correlated: bool,
) {
    let seq = begin_callback_clock_write();
    CALLBACK_CLOCK.prev_base_frames.store(
        CALLBACK_CLOCK.last_base_frames.load(Ordering::Relaxed),
        Ordering::Relaxed,
    );
    CALLBACK_CLOCK.prev_callback_frames.store(
        CALLBACK_CLOCK.last_callback_frames.load(Ordering::Relaxed),
        Ordering::Relaxed,
    );
    CALLBACK_CLOCK.prev_elapsed_nanos.store(
        CALLBACK_CLOCK.last_elapsed_nanos.load(Ordering::Relaxed),
        Ordering::Relaxed,
    );
    CALLBACK_CLOCK
        .last_base_frames
        .store(total_before, Ordering::Relaxed);
    CALLBACK_CLOCK
        .last_callback_frames
        .store(0, Ordering::Relaxed);
    CALLBACK_CLOCK
        .last_device_correlated
        .store(device_correlated, Ordering::Relaxed);
    CALLBACK_CLOCK.last_elapsed_nanos.store(
        if anchor_nanos == 0 {
            0
        } else {
            anchor_nanos.saturating_add(1)
        },
        Ordering::Relaxed,
    );
    end_callback_clock_write(seq);
}

#[inline(always)]
pub fn publish_callback_window_end(total_before: u64, frames: u64) {
    let seq = begin_callback_clock_write();
    CALLBACK_CLOCK
        .last_callback_frames
        .store(frames, Ordering::Relaxed);
    CALLBACK_CLOCK
        .total_frames
        .store(total_before.saturating_add(frames), Ordering::Relaxed);
    end_callback_clock_write(seq);
}

/// Publishes the completed callback clock window in a single seqlock
/// transaction, avoiding the intermediate `last_callback_frames == 0` state
/// and halving per-callback memory barriers.
#[inline(always)]
pub fn publish_callback_window_complete(
    total_before: u64,
    frames: u64,
    anchor_nanos: u64,
    device_correlated: bool,
) {
    let seq = begin_callback_clock_write();
    CALLBACK_CLOCK.prev_base_frames.store(
        CALLBACK_CLOCK.last_base_frames.load(Ordering::Relaxed),
        Ordering::Relaxed,
    );
    CALLBACK_CLOCK.prev_callback_frames.store(
        CALLBACK_CLOCK.last_callback_frames.load(Ordering::Relaxed),
        Ordering::Relaxed,
    );
    CALLBACK_CLOCK.prev_elapsed_nanos.store(
        CALLBACK_CLOCK.last_elapsed_nanos.load(Ordering::Relaxed),
        Ordering::Relaxed,
    );
    CALLBACK_CLOCK
        .last_base_frames
        .store(total_before, Ordering::Relaxed);
    CALLBACK_CLOCK
        .last_callback_frames
        .store(frames, Ordering::Relaxed);
    CALLBACK_CLOCK
        .last_device_correlated
        .store(device_correlated, Ordering::Relaxed);
    CALLBACK_CLOCK.last_elapsed_nanos.store(
        if anchor_nanos == 0 {
            0
        } else {
            anchor_nanos.saturating_add(1)
        },
        Ordering::Relaxed,
    );
    if frames > 0 {
        CALLBACK_CLOCK
            .total_frames
            .store(total_before.saturating_add(frames), Ordering::Relaxed);
    }
    end_callback_clock_write(seq);
}

/// Reads a coherent callback window and samples the same native host clock as
/// its anchors. The clock callback may be retried if publication overlaps it.
pub fn load_callback_clock_snapshot_now<F>(mut clock_nanos: F) -> (u64, CallbackClockWindow)
where
    F: FnMut() -> u64,
{
    loop {
        let seq_start = CALLBACK_CLOCK.seq.load(Ordering::Acquire);
        if seq_start & 1 != 0 {
            std::hint::spin_loop();
            continue;
        }
        let at_nanos = clock_nanos();
        let window = CallbackClockWindow {
            total_frames: CALLBACK_CLOCK.total_frames.load(Ordering::Relaxed),
            last_nanos: CALLBACK_CLOCK.last_elapsed_nanos.load(Ordering::Relaxed),
            last_base_frames: CALLBACK_CLOCK.last_base_frames.load(Ordering::Relaxed),
            last_callback_frames: CALLBACK_CLOCK.last_callback_frames.load(Ordering::Relaxed),
            device_correlated: CALLBACK_CLOCK
                .last_device_correlated
                .load(Ordering::Relaxed),
            prev_nanos: CALLBACK_CLOCK.prev_elapsed_nanos.load(Ordering::Relaxed),
            prev_base_frames: CALLBACK_CLOCK.prev_base_frames.load(Ordering::Relaxed),
            prev_callback_frames: CALLBACK_CLOCK.prev_callback_frames.load(Ordering::Relaxed),
        };
        fence(Ordering::Acquire);
        let seq_end = CALLBACK_CLOCK.seq.load(Ordering::Relaxed);
        if seq_start == seq_end {
            return (at_nanos, window);
        }
    }
}

#[inline(always)]
fn u64_diff_f64(lhs: u64, rhs: u64) -> f64 {
    if lhs >= rhs {
        (lhs - rhs) as f64
    } else {
        -((rhs - lhs) as f64)
    }
}

#[inline(always)]
fn stream_position_frames_from_callback(
    sample_rate: u32,
    start_frame: u64,
    at_nanos: u64,
    cb_nanos_plus_one: u64,
    base_frames: u64,
    buf_frames: u64,
) -> Option<f64> {
    if cb_nanos_plus_one == 0 {
        return None;
    }
    let cb_nanos = cb_nanos_plus_one - 1;
    if at_nanos < cb_nanos {
        return None;
    }
    let dt = ((at_nanos - cb_nanos) as f64) * 1e-9;
    // Guarded unsigned differences and integer rates produce finite, nonnegative frames.
    let frames_since_cb = (dt * f64::from(sample_rate)).min(buf_frames as f64);
    let base_frames = u64_diff_f64(base_frames, start_frame);
    Some((base_frames + frames_since_cb).max(0.0))
}

#[inline(always)]
fn stream_position_frames_from_anchor_pair(
    sample_rate: u32,
    start_frame: u64,
    at_nanos: u64,
    earlier_nanos_plus_one: u64,
    earlier_base_frames: u64,
    later_nanos_plus_one: u64,
    later_base_frames: u64,
) -> Option<f64> {
    if later_nanos_plus_one == 0 {
        return None;
    }
    let later_nanos = later_nanos_plus_one - 1;
    let nominal = (sample_rate != 0).then(|| f64::from(sample_rate) * 1e-9);
    let frames_per_ns = if earlier_nanos_plus_one != 0
        && later_nanos > earlier_nanos_plus_one - 1
        && later_base_frames > earlier_base_frames
    {
        let earlier_nanos = earlier_nanos_plus_one - 1;
        // Ordered u64 anchors guarantee positive, finite spans and slope.
        let nanos_span = (later_nanos - earlier_nanos) as f64;
        let raw_frames_per_ns = (later_base_frames - earlier_base_frames) as f64 / nanos_span;
        match nominal {
            Some(nominal) => raw_frames_per_ns.clamp(
                nominal * (1.0 - MAX_ANCHOR_PAIR_RATE_DEVIATION),
                nominal * (1.0 + MAX_ANCHOR_PAIR_RATE_DEVIATION),
            ),
            None => raw_frames_per_ns,
        }
    } else {
        // If only the newest future anchor is usable (first callback or a
        // backward latency revision), project at nominal rate instead of
        // dropping to undelayed total_frames.
        nominal?
    };
    let dt_ns = u64_diff_f64(at_nanos, later_nanos);
    let base_frames = u64_diff_f64(later_base_frames, start_frame);
    Some((base_frames + dt_ns * frames_per_ns).max(0.0))
}

#[inline(always)]
#[must_use]
pub fn stream_position_frames_from_window(
    sample_rate: u32,
    start_frame: u64,
    at_nanos: u64,
    window: CallbackClockWindow,
) -> Option<f64> {
    if window.device_correlated {
        if window.last_nanos == 0 {
            return None;
        }
        let anchor = window.last_nanos - 1;
        // A new device observation already encodes the current played frame.
        // Older estimates of future buffer starts can move during a refill;
        // their separation must not be interpreted as the device's sample rate.
        let delta_frames = if at_nanos >= anchor {
            ((at_nanos - anchor) as f64 * 1e-9 * f64::from(sample_rate))
                .min(window.last_callback_frames as f64)
        } else {
            -((anchor - at_nanos) as f64 * 1e-9 * f64::from(sample_rate))
        };
        // Subtract integer origins before conversion to retain small differences
        // after long host uptime or a large global emitted-frame count.
        let base_frames = if window.last_base_frames >= start_frame {
            (window.last_base_frames - start_frame) as f64
        } else {
            -((start_frame - window.last_base_frames) as f64)
        };
        return Some((base_frames + delta_frames).max(0.0));
    }
    stream_position_frames_from_callback(
        sample_rate,
        start_frame,
        at_nanos,
        window.last_nanos,
        window.last_base_frames,
        window.last_callback_frames,
    )
    .or_else(|| {
        stream_position_frames_from_callback(
            sample_rate,
            start_frame,
            at_nanos,
            window.prev_nanos,
            window.prev_base_frames,
            window.prev_callback_frames,
        )
    })
    .or_else(|| {
        stream_position_frames_from_anchor_pair(
            sample_rate,
            start_frame,
            at_nanos,
            window.prev_nanos,
            window.prev_base_frames,
            window.last_nanos,
            window.last_base_frames,
        )
    })
}

#[inline(always)]
#[must_use]
pub const fn fallback_stream_position_frames(start_frame: u64, window: CallbackClockWindow) -> f64 {
    window.total_frames.saturating_sub(start_frame) as f64
}

pub struct PlaybackPosMap {
    queue: VecDeque<MusicMapSeg>,
    backlog_frames: i64,
    // True only while the corresponding intervals are ordered and disjoint.
    ordered: bool,
    music_ordered: bool,
}

impl Default for PlaybackPosMap {
    fn default() -> Self {
        Self {
            queue: VecDeque::new(),
            backlog_frames: 0,
            ordered: true,
            music_ordered: true,
        }
    }
}

impl PlaybackPosMap {
    pub fn clear(&mut self) {
        self.queue.clear();
        self.backlog_frames = 0;
        self.ordered = true;
        self.music_ordered = true;
    }

    pub fn insert(&mut self, seg: MusicMapSeg) {
        if seg.frames <= 0
            || !seg.music_start_sec.is_finite()
            || !seg.music_sec_per_frame.is_finite()
        {
            return;
        }
        if let Some(last) = self.queue.back_mut() {
            let contiguous_stream = last.stream_frame_start + last.frames == seg.stream_frame_start;
            let ratio_match = (last.music_sec_per_frame - seg.music_sec_per_frame).abs() <= 1e-9;
            if contiguous_stream && ratio_match && {
                let expected_music_start = last
                    .music_sec_per_frame
                    .mul_add(last.frames as f64, last.music_start_sec);
                (expected_music_start - seg.music_start_sec).abs()
                    <= seg.music_sec_per_frame.abs().max(1e-9)
            } {
                last.frames += seg.frames;
                self.backlog_frames = self.backlog_frames.saturating_add(seg.frames);
                self.cleanup();
                return;
            }
            self.ordered &= last.stream_frame_start as f64 + last.frames as f64
                <= seg.stream_frame_start as f64;
            if self.music_ordered {
                self.music_ordered = seg.music_sec_per_frame >= 0.0
                    && last
                        .music_sec_per_frame
                        .mul_add(last.frames as f64, last.music_start_sec)
                        <= seg.music_start_sec;
            }
        }
        self.music_ordered &= seg.music_sec_per_frame >= 0.0;
        self.backlog_frames = self.backlog_frames.saturating_add(seg.frames);
        self.queue.push_back(seg);
        self.cleanup();
    }

    fn cleanup(&mut self) {
        while self.backlog_frames > MUSIC_POS_MAP_BACKLOG_FRAMES {
            let Some(front) = self.queue.front_mut() else {
                self.backlog_frames = 0;
                break;
            };
            let excess = self.backlog_frames - MUSIC_POS_MAP_BACKLOG_FRAMES;
            if excess >= front.frames {
                // Fully expired segments need no timestamp adjustment.
                self.backlog_frames -= front.frames;
                self.queue.pop_front();
                continue;
            }
            front.stream_frame_start += excess;
            front.music_start_sec = front
                .music_sec_per_frame
                .mul_add(excess as f64, front.music_start_sec);
            front.frames -= excess;
            self.backlog_frames -= excess;
            // Trimming can change the rounded floating endpoint at large
            // stream positions, even though the integer endpoint is unchanged.
            if self.ordered && self.queue.len() > 1 {
                let front = &self.queue[0];
                self.ordered = front.stream_frame_start as f64 + front.frames as f64
                    <= self.queue[1].stream_frame_start as f64;
            }
            if self.music_ordered && self.queue.len() > 1 {
                let front = &self.queue[0];
                self.music_ordered = front
                    .music_sec_per_frame
                    .mul_add(front.frames as f64, front.music_start_sec)
                    <= self.queue[1].music_start_sec;
            }
        }
    }

    #[must_use]
    pub fn search(&self, stream_frame: f64) -> Option<(f64, f64)> {
        if !stream_frame.is_finite() {
            return None;
        }
        if self.ordered
            && let Some(seg) = self.queue.back()
        {
            let start = seg.stream_frame_start as f64;
            if stream_frame >= start {
                let end = start + seg.frames as f64;
                let diff = stream_frame - start;
                if stream_frame < end {
                    return Some((
                        diff.mul_add(seg.music_sec_per_frame, seg.music_start_sec),
                        seg.music_sec_per_frame,
                    ));
                }
                // Extrapolate from the tail only if strictly closer. Rounded
                // ties (including huge queries) still use the first match.
                if stream_frame - end < diff {
                    let music = seg
                        .music_sec_per_frame
                        .mul_add(seg.frames as f64, seg.music_start_sec);
                    return Some((
                        (stream_frame - end).mul_add(seg.music_sec_per_frame, music),
                        seg.music_sec_per_frame,
                    ));
                }
            } else if self.queue.len() > 8 {
                // The audible sample can lag the newest block by many short
                // rate segments. Search only disjoint, ordered intervals.
                let index = self.queue.partition_point(|s| {
                    s.stream_frame_start as f64 + s.frames as f64 <= stream_frame
                });
                let seg = &self.queue[index];
                let start = seg.stream_frame_start as f64;
                if stream_frame >= start {
                    return Some((
                        (stream_frame - start).mul_add(seg.music_sec_per_frame, seg.music_start_sec),
                        seg.music_sec_per_frame,
                    ));
                }
            }
        }
        let mut closest = None;
        let mut closest_dist = f64::INFINITY;
        for seg in &self.queue {
            let start = seg.stream_frame_start as f64;
            let end = start + seg.frames as f64;
            if stream_frame >= start && stream_frame < end {
                let diff = stream_frame - start;
                return Some((
                    diff.mul_add(seg.music_sec_per_frame, seg.music_start_sec),
                    seg.music_sec_per_frame,
                ));
            }
            let start_dist = (stream_frame - start).abs();
            if start_dist < closest_dist {
                closest_dist = start_dist;
                closest = Some((seg, start, false));
            }
            let end_dist = (stream_frame - end).abs();
            if end_dist < closest_dist {
                closest_dist = end_dist;
                closest = Some((seg, end, true));
            }
        }
        // Only extrapolate if no segment contained the query, retaining the
        // chosen endpoint and its arithmetic order.
        closest.map(|(seg, anchor, at_end)| {
            let music = if at_end {
                seg.music_sec_per_frame
                    .mul_add(seg.frames as f64, seg.music_start_sec)
            } else {
                seg.music_start_sec
            };
            (
                (stream_frame - anchor).mul_add(seg.music_sec_per_frame, music),
                seg.music_sec_per_frame,
            )
        })
    }

    /// Inverse of [`search`]: given a music position in seconds, return the
    /// track-relative stream frame at which it plays. Prefers the segment that
    /// contains `music_seconds`; otherwise extrapolates from the nearest segment.
    #[inline]
    #[must_use]
    pub fn invert(&self, music_seconds: f64) -> Option<f64> {
        if !music_seconds.is_finite() {
            return None;
        }
        if self.music_ordered
            && self.queue.len() > 1
            && let Some(seg) = self.queue.back()
        {
            let tail = music_seconds >= seg.music_start_sec;
            let seg = if !tail && self.queue.len() > 8 {
                let index = self.queue.partition_point(|s| {
                    s.music_sec_per_frame.mul_add(s.frames as f64, s.music_start_sec) <= music_seconds
                });
                &self.queue[index]
            } else {
                seg
            };
            let slope = seg.music_sec_per_frame;
            let end = slope.mul_add(seg.frames as f64, seg.music_start_sec);
            if slope != 0.0
                && music_seconds >= seg.music_start_sec
                && (music_seconds < end
                    || (tail && music_seconds - end < music_seconds - seg.music_start_sec))
            {
                return Some(
                    seg.stream_frame_start as f64 + (music_seconds - seg.music_start_sec) / slope,
                );
            }
        }
        let mut closest = None;
        let mut closest_dist = f64::INFINITY;
        for seg in &self.queue {
            let sec_per_frame = seg.music_sec_per_frame;
            // Insertion rejects non-finite slopes; zero slopes remain non-invertible.
            if sec_per_frame == 0.0 {
                continue;
            }
            let start_sec = seg.music_start_sec;
            let end_sec = sec_per_frame.mul_add(seg.frames as f64, start_sec);
            let (lo, hi) = if start_sec <= end_sec {
                (start_sec, end_sec)
            } else {
                (end_sec, start_sec)
            };
            if music_seconds >= lo && music_seconds < hi {
                return Some(
                    seg.stream_frame_start as f64 + (music_seconds - start_sec) / sec_per_frame,
                );
            }
            let clamped = music_seconds.clamp(lo, hi);
            let dist = (music_seconds - clamped).abs();
            if dist < closest_dist {
                closest_dist = dist;
                closest = Some(seg);
            }
        }
        // Distance selection needs no division. Keep the first nearest segment
        // on ties and convert only the selected result back to a stream frame.
        closest.map(|seg| {
            seg.stream_frame_start as f64
                + (music_seconds - seg.music_start_sec) / seg.music_sec_per_frame
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CallbackClockWindow, MUSIC_POS_MAP_BACKLOG_FRAMES, PlaybackPosMap, fallback_music_position,
        music_clock_seed_enabled, music_nanos_from_seconds, normalized_music_rate,
        stream_position_frames_from_window,
    };
    use crate::MusicMapSeg;

    #[test]
    fn fallback_music_position_uses_positive_cut_origin() {
        let (music_sec, slope) = fallback_music_position(0.25, 37.5, 1.5);

        assert!((music_sec - 37.875).abs() <= 0.000_01);
        assert!((slope - 1.5).abs() <= 0.000_01);
    }

    #[test]
    fn fallback_music_position_rate_scales_negative_lead_in() {
        let (lead_music_sec, lead_slope) = fallback_music_position(0.25, -1.0, 2.0);
        let (zero_music_sec, zero_slope) = fallback_music_position(0.5, -1.0, 2.0);
        let (song_music_sec, song_slope) = fallback_music_position(0.75, -1.0, 2.0);

        assert!((lead_music_sec - -0.5).abs() <= 0.000_01);
        assert!((lead_slope - 2.0).abs() <= 0.000_01);
        assert!(zero_music_sec.abs() <= 0.000_01);
        assert!((zero_slope - 2.0).abs() <= 0.000_01);
        assert!((song_music_sec - 0.5).abs() <= 0.000_01);
        assert!((song_slope - 2.0).abs() <= 0.000_01);
    }

    #[test]
    fn fallback_music_position_sanitizes_invalid_inputs() {
        for stream_seconds in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                fallback_music_position(stream_seconds, 37.5, 1.5),
                (37.5, 1.5)
            );
        }
        for cut_start in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(fallback_music_position(0.25, cut_start, 1.5), (0.375, 1.5));
        }
        for rate in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let (seconds, slope) = fallback_music_position(3_600.000_1, 0.000_2, rate);
            assert_eq!(music_nanos_from_seconds(seconds), 3_600_000_300_000);
            assert_eq!(slope, 1.0);
        }
    }

    #[test]
    fn normalized_music_rate_uses_unity_for_invalid_rate() {
        assert_eq!(normalized_music_rate(1.5), 1.5);
        assert_eq!(normalized_music_rate(0.0), 1.0);
        assert_eq!(normalized_music_rate(-1.0), 1.0);
        assert_eq!(normalized_music_rate(f32::NAN), 1.0);
    }

    #[test]
    fn music_clock_seed_is_enabled_for_nonzero_cuts() {
        assert!(music_clock_seed_enabled(0.001));
        assert!(!music_clock_seed_enabled(0.0));
        assert!(music_clock_seed_enabled(-1.0));
        assert!(!music_clock_seed_enabled(f64::NAN));
    }

    #[test]
    fn music_nanos_from_seconds_rounds_saturates_and_rejects_non_finite() {
        assert_eq!(music_nanos_from_seconds(1.25), 1_250_000_000);
        assert_eq!(music_nanos_from_seconds(-0.5), -500_000_000);
        assert_eq!(music_nanos_from_seconds(0.5e-9), 1);
        assert_eq!(music_nanos_from_seconds(-0.5e-9), -1);
        assert_eq!(music_nanos_from_seconds(f64::MAX), i64::MAX);
        assert_eq!(music_nanos_from_seconds(f64::MIN), i64::MIN);
        assert_eq!(music_nanos_from_seconds(f64::INFINITY), 0);
        assert_eq!(music_nanos_from_seconds(f64::NEG_INFINITY), 0);
        assert_eq!(music_nanos_from_seconds(f64::NAN), 0);
    }

    #[test]
    fn callback_position_bounds_playback_and_retains_small_frame_differences() {
        for start in [1_000, (1 << 53) + 123, u64::MAX - 1_000] {
            let anchor = 1 << 60;
            for (base, elapsed_ns, expected) in [
                (start, 0, 0.0),
                (start, 1_000_000, 48.0),
                (start, 100_000_000, 128.0),
                (start - 64, 0, 0.0),
                (start - 64, 1_000_000, 0.0),
                (start - 64, 2_000_000, 32.0),
                (start + 64, 0, 64.0),
            ] {
                let actual = super::stream_position_frames_from_callback(
                    48_000, start, anchor + elapsed_ns, anchor + 1, base, 128,
                ).unwrap();
                assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
            }
            assert_eq!(super::stream_position_frames_from_callback(
                48_000, start, anchor - 1, anchor + 1, start, 128,
            ), None);
            assert_eq!(super::stream_position_frames_from_callback(
                48_000, start, anchor, 0, start, 128,
            ), None);
        }
    }

    #[test]
    fn stream_position_is_invariant_under_host_and_frame_origin_changes() {
        let window = CallbackClockWindow {
            total_frames: 10_256,
            last_nanos: 1_002_666_668,
            last_base_frames: 10_128,
            last_callback_frames: 128,
            prev_nanos: 1_000_000_001,
            prev_base_frames: 10_000,
            prev_callback_frames: 128,
            ..Default::default()
        };
        for device_correlated in [false, true] {
            let window = CallbackClockWindow { device_correlated, ..window };
            // Before both future anchors, in the previous callback, in the new
            // callback, and beyond rendered audio exercise every evaluation path.
            for at in [999_500_123, 1_000_000_000, 1_001_333_333,
                       1_002_666_667, 1_003_666_668, 1_100_000_000] {
                let expected = stream_position_frames_from_window(48_000, 9_000, at, window);
                for host_origin in [0, (1 << 53) + 137, 1 << 60] {
                    for frame_origin in [0, (1 << 53) + 99] {
                        let shifted = CallbackClockWindow {
                            total_frames: window.total_frames + frame_origin,
                            last_nanos: window.last_nanos + host_origin,
                            last_base_frames: window.last_base_frames + frame_origin,
                            prev_nanos: window.prev_nanos + host_origin,
                            prev_base_frames: window.prev_base_frames + frame_origin,
                            ..window
                        };
                        let actual = stream_position_frames_from_window(
                            48_000, 9_000 + frame_origin, at + host_origin, shifted,
                        );
                        assert_eq!(actual, expected,
                            "at={at} host_origin={host_origin} frame_origin={frame_origin} correlated={device_correlated}");
                    }
                }
            }
        }
    }

    #[test]
    fn stream_clock_extrapolates_back_before_future_callback_anchor() {
        let frames = stream_position_frames_from_window(
            48_000,
            1_000,
            7_000_000,
            CallbackClockWindow {
                total_frames: 1_720,
                last_nanos: 15_000_001,
                last_base_frames: 1_480,
                last_callback_frames: 240,
                device_correlated: false,
                prev_nanos: 10_000_001,
                prev_base_frames: 1_240,
                prev_callback_frames: 240,
            },
        )
        .unwrap();

        assert!((frames - 96.0).abs() <= 1e-6, "frames={frames}");
    }

    #[test]
    fn anchor_pair_bounds_latency_update_slope_and_handles_reversals() {
        // Reproduces a 5 ms PulseAudio buffer pair whose estimated anchors
        // compressed from 5 ms to 3.042 ms (~23 ms ahead of `at_nanos`).
        let at = 1_000_000_000u64;
        let start = 1_000u64;
        let compressed = CallbackClockWindow {
            total_frames: 3_720,
            last_nanos: at + 23_000_000 + 1,
            last_base_frames: 3_480,
            last_callback_frames: 240,
            device_correlated: false,
            prev_nanos: at + 19_958_000 + 1,
            prev_base_frames: 3_240,
            prev_callback_frames: 240,
        };
        let frames = stream_position_frames_from_window(48_000, start, at, compressed).unwrap();
        let nominal_frames = (3_480 - start) as f64 - 23_000_000.0 * 48_000e-9;
        // Clamped within ±0.2% over 23 ms (~2.2 frames = 0.046 ms), never ~600 frames.
        assert!(
            (frames - nominal_frames).abs() <= 2.5,
            "frames={frames} nominal={nominal_frames}"
        );

        // If a latency revision moves the latest anchor earlier than the
        // previous one (or on the first callback with no previous anchor),
        // project from the latest anchor at nominal rate instead of returning None.
        for (prev_nanos, prev_base_frames) in [(0, 0), (at + 25_000_000 + 1, 3_240)] {
            let window = CallbackClockWindow {
                prev_nanos,
                prev_base_frames,
                ..compressed
            };
            let frames = stream_position_frames_from_window(48_000, start, at, window).unwrap();
            assert!(
                (frames - nominal_frames).abs() <= 1e-6,
                "frames={frames} nominal={nominal_frames}"
            );
        }
    }

    #[test]
    fn device_clock_uses_the_latest_position_during_buffer_refill() {
        for (base, previous_base, anchor, previous_anchor, played) in [
            (24_880, 24_752, 1_008_500_000, 1_003_333_333, 24_472),
            (26_304, 26_176, 1_024_666_666, 1_019_500_000, 25_120),
        ] {
            for previous_anchor in [previous_anchor, 999_000_000] {
                let window = CallbackClockWindow {
                    total_frames: base + 128,
                    last_nanos: anchor + 1,
                    last_base_frames: base,
                    last_callback_frames: 128,
                    device_correlated: true,
                    prev_nanos: previous_anchor + 1,
                    prev_base_frames: previous_base,
                    prev_callback_frames: 128,
                };
                let actual =
                    stream_position_frames_from_window(48_000, 1_000, 1_000_000_000, window)
                        .unwrap();
                assert!((actual - (played - 1_000) as f64).abs() < 0.000_1);
            }
        }
    }

    #[test]
    fn device_clock_preserves_small_deltas_and_bounds_the_emitted_interval() {
        let epoch = 1 << 60;
        let start = (1 << 53) + 123;
        let window = CallbackClockWindow {
            total_frames: start + 608,
            last_nanos: epoch + 1,
            last_base_frames: start + 480,
            last_callback_frames: 128,
            device_correlated: true,
            ..Default::default()
        };
        for (at, expected) in [
            (epoch - 20_000_000, 0.0),
            (epoch - 5_000_000, 240.0),
            (epoch, 480.0),
            (epoch + 1_000_000, 528.0),
            (epoch + 1_000_000_000, 608.0),
        ] {
            let actual = stream_position_frames_from_window(48_000, start, at, window).unwrap();
            assert!((actual - expected).abs() < 1e-9);
        }
        assert_eq!(
            stream_position_frames_from_window(
                48_000,
                start,
                epoch,
                CallbackClockWindow {
                    last_nanos: 0,
                    ..window
                }
            ),
            None
        );
    }

    #[test]
    fn ordered_playback_lookups_match_first_nearest_scan_bit_for_bit() {
        let mut map = PlaybackPosMap::default();
        for i in 0..400 {
            map.insert(MusicMapSeg {
                stream_frame_start: 601 * i,
                frames: 500,
                music_start_sec: i as f64 * 0.25,
                music_sec_per_frame: if i % 13 == 0 { 0.0 } else { 1.0 / 4096.0 },
            });
        }
        assert!(map.ordered && map.music_ordered);
        assert!(map.queue.front().unwrap().stream_frame_start > 0);
        let reference = PlaybackPosMap {
            queue: map.queue.clone(),
            ordered: false,
            music_ordered: false,
            ..PlaybackPosMap::default()
        };
        let check = |frame, music| {
            let bits = |(time, slope): (f64, f64)| (time.to_bits(), slope.to_bits());
            assert_eq!(map.search(frame).map(bits), reference.search(frame).map(bits));
            assert_eq!(
                map.invert(music).map(f64::to_bits),
                reference.invert(music).map(f64::to_bits)
            );
        };
        for i in 230..405 {
            for offset in [-1.0, 0.0, 0.5, 499.99, 500.0, 550.5, 600.0] {
                check((601 * i) as f64 + offset, i as f64 * 0.25 + offset / 4096.0);
            }
        }
        check(f64::MAX, f64::MAX);
        check(f64::MIN, f64::MIN);
    }

    #[test]
    fn playback_pos_map_extrapolates_past_last_segment() {
        let mut map = PlaybackPosMap::default();
        map.insert(MusicMapSeg {
            stream_frame_start: 0,
            frames: 48_000,
            music_start_sec: 0.0,
            music_sec_per_frame: 1.0 / 48_000.0,
        });

        let (music_sec, sec_per_frame) = map.search(60_000.0).unwrap();
        assert!((music_sec - 1.25).abs() <= 1e-9, "music_sec={music_sec}");
        assert!(
            (sec_per_frame - (1.0 / 48_000.0)).abs() <= 1e-12,
            "sec_per_frame={sec_per_frame}"
        );
    }

    #[test]
    fn playback_pos_map_trims_large_segment_without_emptying() {
        let mut map = PlaybackPosMap::default();
        map.insert(MusicMapSeg {
            stream_frame_start: 0,
            frames: 48_000,
            music_start_sec: 0.0,
            music_sec_per_frame: 1.0 / 48_000.0,
        });
        map.insert(MusicMapSeg {
            stream_frame_start: 48_000,
            frames: 48_000,
            music_start_sec: 1.0,
            music_sec_per_frame: 1.0 / 48_000.0,
        });

        assert_eq!(map.backlog_frames, MUSIC_POS_MAP_BACKLOG_FRAMES);
        assert_eq!(map.queue.len(), 1);
        let seg = map.queue.front().unwrap();
        assert_eq!(seg.stream_frame_start, 16_000);
        assert_eq!(seg.frames, MUSIC_POS_MAP_BACKLOG_FRAMES);

        let (music_sec, _) = map.search(95_000.0).unwrap();
        assert!((music_sec - (95_000.0 / 48_000.0)).abs() <= 1e-9);
    }

    #[test]
    fn playback_pos_map_invert_round_trips_within_segment() {
        let mut map = PlaybackPosMap::default();
        map.insert(MusicMapSeg {
            stream_frame_start: 1_000,
            frames: 48_000,
            music_start_sec: 2.0,
            music_sec_per_frame: 1.0 / 48_000.0,
        });

        let frame = map.invert(2.5).unwrap();
        assert!((frame - 25_000.0).abs() <= 1e-6, "frame={frame}");

        let (music_sec, _) = map.search(frame).unwrap();
        assert!((music_sec - 2.5).abs() <= 1e-9, "music_sec={music_sec}");
    }

    #[test]
    fn playback_pos_map_invert_extrapolates_past_last_segment() {
        let mut map = PlaybackPosMap::default();
        map.insert(MusicMapSeg {
            stream_frame_start: 0,
            frames: 48_000,
            music_start_sec: 0.0,
            music_sec_per_frame: 1.0 / 48_000.0,
        });

        let frame = map.invert(1.25).unwrap();
        assert!((frame - 60_000.0).abs() <= 1e-6, "frame={frame}");
    }

    #[test]
    fn playback_pos_map_invert_rejects_empty_and_non_finite() {
        let empty = PlaybackPosMap::default();
        assert!(empty.invert(1.0).is_none());

        let mut map = PlaybackPosMap::default();
        map.insert(MusicMapSeg {
            stream_frame_start: 0,
            frames: 48_000,
            music_start_sec: 0.0,
            music_sec_per_frame: 1.0 / 48_000.0,
        });
        assert!(map.invert(f64::NAN).is_none());
    }

    #[test]
    fn playback_pos_map_validates_slopes_on_insert() {
        let mut map = PlaybackPosMap::default();
        for slope in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            map.insert(MusicMapSeg {
                frames: 48_000,
                music_sec_per_frame: slope,
                ..MusicMapSeg::default()
            });
            assert!(map.search(0.0).is_none());
            assert!(map.invert(0.0).is_none());
        }
        for slope in [0.0, -0.0] {
            map.clear();
            map.insert(MusicMapSeg {
                frames: 48_000,
                music_start_sec: 1.0,
                music_sec_per_frame: slope,
                ..MusicMapSeg::default()
            });
            assert_eq!(map.search(24_000.0).unwrap().0, 1.0);
            assert!(map.invert(1.0).is_none());
        }
        map.clear();
        map.insert(MusicMapSeg {
            frames: 96_000,
            music_start_sec: 2.0,
            music_sec_per_frame: -1.0 / 48_000.0,
            ..MusicMapSeg::default()
        });
        // Cleanup trims this reverse-playback segment but preserves its slope.
        let frame = map.invert(1.0).unwrap();
        assert!((frame - 48_000.0).abs() <= 1e-9);
        assert!((map.search(frame).unwrap().0 - 1.0).abs() <= 1e-9);
    }
}
