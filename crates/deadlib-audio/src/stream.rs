//! Buffered playback of resolved audio paths on a decoder worker.
//!
//! The manager owns the output session and serializes stream commands. Decoder
//! workers reuse planar/SOLA buffers and the fixed music-block pool; the render
//! callback only consumes and recycles prepared blocks. Dropping every command
//! sender shuts down the output before the manager releases that pool.

mod processing;
mod runtime;
mod stretch;

use deadlib_audio_core::{MusicBlockTiming, MusicBlockWriter, normalized_music_rate};
use deadlib_audio_decode as decode;
use deadlib_audio_decode::resample::{
    OUT_FRAMES_PER_CALL, PLANAR_INPUT_CAP_FRAMES, PlanarAccum, append_channel_mapped_i16,
    apply_fade_envelope, drop_front_samples, resampler_params, saturating_i64_from_u64,
    write_channel_mapped_i16, write_resampler_output,
};
#[cfg(windows)]
use deadlib_platform::windows_rt::{ThreadRole, boost_current_thread};
use log::{debug, error, warn};
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{Async, FixedAsync, Indexing, ResampleError, Resampler, ResamplerConstructionError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use processing::MusicStages;
#[doc(inline)]
pub use runtime::{MusicStreamRuntime, StreamCommand, StreamReady, start};

/// Source start and output-time duration/fades for one playback segment.
#[derive(Clone, Copy, Debug)]
pub struct Cut {
    /// Source position in seconds; negative values prepend rate-scaled silence.
    pub start_sec: f64,
    /// Output duration in seconds, or infinity to decode until EOF.
    pub length_sec: f64,
    pub fade_in_sec: f64,
    pub fade_out_sec: f64,
}

impl Default for Cut {
    fn default() -> Self {
        Self {
            start_sec: 0.0,
            length_sec: f64::INFINITY,
            fade_in_sec: 0.0,
            fade_out_sec: 0.0,
        }
    }
}

const SILENCE_CHUNK_FRAMES: usize = 2048;
const MIN_MUSIC_RATE: f32 = 0.05;
const MAX_MUSIC_RATE: f32 = 8.0;
const MAX_PACKET_START_SNAP_SEC: f64 = 0.25;
const RESAMPLE_MAX_RELATIVE_RATIO: f64 = 64.0;
// Ignore implausibly large untrusted metadata instead of making one enormous
// speculative allocation. Eight million i16 samples cover more than a minute
// of stereo SFX at 48 kHz while keeping preload spikes bounded.
const MAX_SFX_PREALLOC_SAMPLES: usize = 8 * 1024 * 1024;
/// Threshold used everywhere to decide whether a music `rate` value is
/// "effectively 1.0". Picked to be smaller than any musically meaningful
/// rate change but well above the noise of `f32` round-tripping through
/// atomic storage. Used to gate SOLA activation, direct-audio passthrough,
/// and resampler/SOLA rebuilds, so all three stay in agreement (otherwise
/// a rate like 1.0001 could activate SOLA without triggering rebuild).
const RATE_EPS: f32 = 0.0005;

fn new_resampler(
    ratio: f64,
    max_relative_ratio: f64,
    channels: usize,
) -> Result<Async<f32>, ResamplerConstructionError> {
    Async::new_sinc(
        ratio,
        max_relative_ratio,
        &resampler_params(),
        OUT_FRAMES_PER_CALL,
        channels,
        FixedAsync::Output,
    )
}

// Both packet data and EOF padding already own planar vectors. The adapter
// borrows them directly; Indexing selects the live prefix without allocating
// per-channel slice handles, including for layouts wider than 7.1.
fn process_resampler(
    resampler: &mut Async<f32>,
    input: &[Vec<f32>],
    input_offset: usize,
    output: &mut [Vec<f32>],
) -> Result<(usize, usize), ResampleError> {
    let channels = resampler.nbr_channels();
    let input_frames = input_offset + resampler.input_frames_next();
    let input = SequentialSliceOfVecs::new(input, channels, input_frames)
        .expect("planar input holds every requested frame after the offset");
    let output_frames = resampler.output_frames_max();
    let mut output = SequentialSliceOfVecs::new_mut(output, channels, output_frames)
        .expect("resampler output allocation matches its channel and frame counts");
    let indexing = Indexing::new().input_offset(input_offset);
    resampler.process_into_buffer(&input, &mut output, Some(&indexing))
}

fn compat_lead_frames(ratio: f64) -> usize {
    // Rubato 0.16 obtained the sinc lookahead by requesting extra input before
    // its first fixed-output block. Rubato 4 emits that lookahead as leading
    // output instead, so trim the equivalent frames to preserve our alignment.
    let half_sinc = resampler_params().sinc_len / 2;
    (half_sinc.saturating_sub(1) as f64 * ratio).round() as usize
}

fn trim_resampler_lead(samples: &mut Vec<i16>, channels: usize, frames_left: &mut usize) {
    if channels == 0 || *frames_left == 0 {
        return;
    }
    let drop_frames = (*frames_left).min(samples.len() / channels);
    drop_front_samples(samples, drop_frames * channels);
    *frames_left -= drop_frames;
}

/// Sample rate and interleaved channel count accepted by the output transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputFormat {
    pub sample_rate_hz: u32,
    pub channels: usize,
}

/// Source options, output format and timeline generation fixed at decoder start.
#[derive(Debug)]
pub struct MusicDecodeContext {
    pub decode_options: decode::DecodeOptions,
    pub output: OutputFormat,
    pub generation: u64,
}

/// A handle to a streaming music track.
pub struct MusicStream {
    pub thread: thread::JoinHandle<MusicBlockWriter>,
    control: Arc<MusicControl>,
}

struct MusicControl {
    stop_signal: AtomicBool,
    rate_bits: AtomicU32,
    preserve_pitch: AtomicBool,
    generation: AtomicU64,
    completed: AtomicBool,
    wake: DecoderWake,
}

impl MusicControl {
    fn complete(&self, writer: &MusicBlockWriter) {
        // Pair this store/load with runtime's generation store/completed load.
        // SeqCst prevents both sides from missing each other's publication:
        // either this load sees the command, or the manager sees completion
        // and joins before publishing readiness with the returned writer.
        self.completed.store(true, Ordering::SeqCst);
        if !self.stop_signal.load(Ordering::Acquire) {
            writer.publish_generation_ready(self.generation.load(Ordering::SeqCst));
        }
    }
}

struct DecoderWake {
    sequence: AtomicU64,
    thread: OnceLock<thread::Thread>,
}

impl DecoderWake {
    const fn new() -> Self {
        Self {
            sequence: AtomicU64::new(0),
            thread: OnceLock::new(),
        }
    }

    fn register_current(&self) {
        assert!(
            self.thread.set(thread::current()).is_ok(),
            "music decoder wake handle registered more than once"
        );
    }

    fn notify(&self) {
        self.sequence.fetch_add(1, Ordering::Release);
        if let Some(thread) = self.thread.get() {
            thread.unpark();
        }
    }
}

struct MusicBackpressure {
    sample_rate_hz: u32,
    capacity_blocks: usize,
    low_blocks: usize,
    high_blocks: usize,
    transition_prefill_blocks: usize,
    generation: u64,
    transition: bool,
    await_render_drain: bool,
    transition_ready: bool,
    transition_published: usize,
}

// Keep enough already-decoded audio to cover the measured Ogg + rubato rebuild
// after a live rate change. The producer then refills in roughly 100 ms batches;
// the 700 ms pool still leaves about 200 ms of unpublished transition capacity.
const MUSIC_LOW_WATER_MS: usize = 400;
const MUSIC_REFILL_BATCH_MS: usize = 100;
const MUSIC_TRANSITION_PREFILL_MS: usize = 100;

fn duration_blocks(sample_rate_hz: u32, millis: usize) -> usize {
    (sample_rate_hz.max(1) as usize)
        .saturating_mul(millis)
        .div_ceil(1_000)
        .div_ceil(deadlib_audio_core::ring::MUSIC_BLOCK_FRAMES)
        .max(1)
}

fn block_duration(blocks: usize, sample_rate_hz: u32) -> Duration {
    let frames =
        (blocks as u128).saturating_mul(deadlib_audio_core::ring::MUSIC_BLOCK_FRAMES as u128);
    let nanos = frames
        .saturating_mul(1_000_000_000)
        .div_ceil(u128::from(sample_rate_hz.max(1)))
        .min(u128::from(u64::MAX));
    Duration::from_nanos(nanos as u64)
}

impl MusicBackpressure {
    fn new(sample_rate_hz: u32, capacity_blocks: usize, generation: u64) -> Self {
        let capacity_blocks = capacity_blocks.max(1);
        let low_blocks = duration_blocks(sample_rate_hz, MUSIC_LOW_WATER_MS)
            .min(capacity_blocks.saturating_sub(2).max(1));
        let high_blocks = low_blocks
            .saturating_add(duration_blocks(sample_rate_hz, MUSIC_REFILL_BATCH_MS))
            .min(capacity_blocks.saturating_sub(1).max(low_blocks));
        let transition_prefill_blocks =
            duration_blocks(sample_rate_hz, MUSIC_TRANSITION_PREFILL_MS)
                .min(capacity_blocks.saturating_sub(1).max(1));
        Self {
            sample_rate_hz,
            capacity_blocks,
            low_blocks,
            high_blocks,
            transition_prefill_blocks,
            generation,
            transition: true,
            await_render_drain: false,
            transition_ready: false,
            transition_published: 0,
        }
    }

    fn wait_before_push(
        &mut self,
        writer: &MusicBlockWriter,
        generation: u64,
        control: &MusicControl,
    ) -> bool {
        if generation != self.generation {
            self.generation = generation;
            self.transition = true;
            self.await_render_drain = true;
            self.transition_ready = false;
            self.transition_published = 0;
        }

        let outstanding = writer.outstanding_blocks();
        if self.transition
            && self.transition_ready
            && self.await_render_drain
            && writer.render_drained_generation() == generation
        {
            self.transition = false;
        }
        if self.transition {
            if outstanding < self.capacity_blocks {
                return false;
            }
            self.wait(control, generation, block_duration(1, self.sample_rate_hz));
            return true;
        }

        if outstanding < self.high_blocks {
            return false;
        }
        let blocks_to_low = outstanding.saturating_sub(self.low_blocks.saturating_add(1));
        self.wait(
            control,
            generation,
            block_duration(blocks_to_low, self.sample_rate_hz),
        );
        true
    }

    fn note_pushed(&mut self, writer: &MusicBlockWriter, generation: u64) {
        if !self.transition || generation != self.generation {
            return;
        }
        self.transition_published = self.transition_published.saturating_add(1);
        if !self.transition_ready && self.transition_published >= self.transition_prefill_blocks {
            writer.publish_generation_ready(generation);
            self.transition_ready = true;
            if !self.await_render_drain {
                self.transition = false;
            }
        }
    }

    fn wait_for_credit(&self, control: &MusicControl, generation: u64) {
        self.wait(control, generation, block_duration(1, self.sample_rate_hz));
    }

    fn wait(&self, control: &MusicControl, generation: u64, duration: Duration) {
        let sequence = control.wake.sequence.load(Ordering::Acquire);
        if control.stop_signal.load(Ordering::Acquire)
            || control.generation.load(Ordering::Acquire) != generation
        {
            return;
        }
        if control.wake.sequence.load(Ordering::Acquire) != sequence {
            return;
        }
        thread::park_timeout(duration);
    }
}

#[must_use]
/// Snaps forward to a codec packet boundary when it is within 250 milliseconds.
/// Returns the requested start when probing fails or the boundary is too far away.
pub fn snap_music_start_sec(path: &Path, start_sec: f64) -> f64 {
    let Ok(Some(snapped)) = decode::snap_start_forward_to_packet(path, start_sec) else {
        return start_sec;
    };
    if snapped < start_sec || snapped - start_sec > MAX_PACKET_START_SNAP_SEC {
        return start_sec;
    }
    if (snapped - start_sec).abs() > f64::EPSILON {
        debug!("Snapped music cut start from {start_sec:.6}s to packet boundary {snapped:.6}s.");
    }
    snapped
}

fn push_music_block(
    writer: &mut MusicBlockWriter,
    block: &[i16],
    out_channels: usize,
    timing: MusicBlockTiming,
    control: &MusicControl,
    backpressure: &mut MusicBackpressure,
) -> Result<f64, Box<dyn std::error::Error + Send + Sync>> {
    if block.is_empty() || out_channels == 0 {
        return Ok(timing.music_start_sec);
    }
    debug_assert_eq!(writer.channels(), out_channels);
    let mut sample_offset = 0usize;
    let mut next_music_sec = timing.music_start_sec;
    while sample_offset < block.len() {
        if control.stop_signal.load(Ordering::Acquire) {
            return Ok(next_music_sec);
        }
        if control.generation.load(Ordering::Acquire) != timing.generation {
            let remaining_frames = (block.len() - sample_offset) / out_channels;
            return Ok(
                (remaining_frames as f64).mul_add(timing.music_sec_per_frame, next_music_sec)
            );
        }
        if backpressure.wait_before_push(writer, timing.generation, control) {
            continue;
        }
        let pushed = writer.try_push(
            &block[sample_offset..],
            MusicBlockTiming {
                generation: timing.generation,
                music_start_sec: next_music_sec,
                music_sec_per_frame: timing.music_sec_per_frame,
            },
        );
        if pushed == 0 {
            backpressure.wait_for_credit(control, timing.generation);
            continue;
        }
        backpressure.note_pushed(writer, timing.generation);
        let chunk_frames = pushed / out_channels;
        sample_offset += pushed;
        next_music_sec = (chunk_frames as f64).mul_add(timing.music_sec_per_frame, next_music_sec);
    }
    Ok(next_music_sec)
}

fn push_silence(
    writer: &mut MusicBlockWriter,
    silence_frames: usize,
    out_channels: usize,
    music_start_sec: f64,
    music_sec_per_frame: f64,
    control: &MusicControl,
    backpressure: &mut MusicBackpressure,
) -> Result<f64, Box<dyn std::error::Error + Send + Sync>> {
    if silence_frames == 0 || out_channels == 0 {
        return Ok(music_start_sec);
    }
    let mut next_music_sec = music_start_sec;
    let owned_silence;
    let silence_chunk: &[i16] = if out_channels <= 8 {
        // Mono through 7.1 borrow 32 KiB of immutable zeros instead of allocating
        // and clearing a fresh buffer at every negative-start playback.
        static SILENCE: [i16; SILENCE_CHUNK_FRAMES * 8] = [0; SILENCE_CHUNK_FRAMES * 8];
        &SILENCE[..SILENCE_CHUNK_FRAMES * out_channels]
    } else {
        owned_silence = vec![0; SILENCE_CHUNK_FRAMES * out_channels];
        &owned_silence
    };
    let mut frames_left = silence_frames;
    while frames_left > 0 {
        let chunk_frames = frames_left.min(SILENCE_CHUNK_FRAMES);
        let chunk_samples = chunk_frames * out_channels;
        let generation = control.generation.load(Ordering::Acquire);
        next_music_sec = push_music_block(
            writer,
            &silence_chunk[..chunk_samples],
            out_channels,
            MusicBlockTiming {
                generation,
                music_start_sec: next_music_sec,
                music_sec_per_frame,
            },
            control,
            backpressure,
        )?;
        frames_left -= chunk_frames;
    }
    Ok(next_music_sec)
}

#[inline(always)]
fn lead_in_silence_timing(cut_start_sec: f64, rate: f32, sample_rate_hz: u32) -> (usize, f64) {
    let rate = normalized_music_rate(rate).clamp(MIN_MUSIC_RATE, MAX_MUSIC_RATE);
    let sample_rate = f64::from(sample_rate_hz.max(1));
    let real_seconds = (-cut_start_sec).max(0.0) / f64::from(rate);
    (
        (real_seconds * sample_rate).round() as usize,
        f64::from(rate) / sample_rate,
    )
}

/// Starts a decoder worker that returns its pooled block writer when joined.
/// Use [`MusicStreamRuntime`] to coordinate cancellation and live rate changes.
pub fn spawn_music_decoder_thread(
    path: PathBuf,
    cut: Cut,
    looping: bool,
    rate: f32,
    preserve_pitch: bool,
    writer: MusicBlockWriter,
    context: MusicDecodeContext,
) -> MusicStream {
    let control = Arc::new(MusicControl {
        stop_signal: AtomicBool::new(false),
        rate_bits: AtomicU32::new(rate.to_bits()),
        preserve_pitch: AtomicBool::new(preserve_pitch),
        generation: AtomicU64::new(context.generation),
        completed: AtomicBool::new(false),
        wake: DecoderWake::new(),
    });
    let decoder_control = Arc::clone(&control);

    let thread = thread::spawn(move || {
        let mut writer = writer;
        decoder_control.wake.register_current();
        // Dev/test profiles unwind and can return the writer after a decoder
        // panic. Shipped profiles abort the process per the workspace policy.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            #[cfg(windows)]
            let _thread_policy = boost_current_thread(ThreadRole::AudioDecode);
            music_decoder_thread_loop(path, cut, looping, &decoder_control, &mut writer, context)
        }));
        match result {
            Ok(Ok(())) => {}
            Ok(Err(err)) => error!("Music decoder thread failed: {err}"),
            Err(_) => {
                decoder_control.complete(&writer);
                error!("Music decoder thread panicked; transport writer recovered.");
            }
        }
        writer
    });

    MusicStream { thread, control }
}

#[inline]
fn secs_to_frames(seconds: f64, sample_rate: u32) -> u64 {
    if seconds.is_finite() {
        (seconds.max(0.0) * f64::from(sample_rate)).round() as u64
    } else {
        0
    }
}

#[inline]
const fn seek_preroll_in_frames(seek_ok: bool, start_frame: u64, seek_start_frame: u64) -> u64 {
    if seek_ok {
        start_frame.saturating_sub(seek_start_frame)
    } else {
        0
    }
}

#[inline]
fn music_output_start_sec(
    seek_ok: bool,
    seek_start_frame: u64,
    cut_start_sec: f64,
    sample_rate_hz: u32,
) -> f64 {
    if seek_ok {
        seek_start_frame as f64 / f64::from(sample_rate_hz.max(1))
    } else {
        cut_start_sec.max(0.0)
    }
}

fn sfx_output_capacity(frames_total_hint: Option<u64>, in_hz: u32, output: OutputFormat) -> usize {
    let Some(input_frames) = frames_total_hint else {
        return 0;
    };
    if in_hz == 0 || output.sample_rate_hz == 0 || output.channels == 0 {
        return 0;
    }
    let numerator = u128::from(input_frames) * u128::from(output.sample_rate_hz);
    let output_frames = numerator.div_ceil(u128::from(in_hz));
    let samples = output_frames.saturating_mul(output.channels as u128);
    usize::try_from(samples)
        .ok()
        .filter(|&samples| samples <= MAX_SFX_PREALLOC_SAMPLES)
        .unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn music_decoder_thread_loop(
    path: PathBuf,
    cut: Cut,
    looping: bool,
    control: &MusicControl,
    writer: &mut MusicBlockWriter,
    context: MusicDecodeContext,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut backpressure = MusicBackpressure::new(
        context.output.sample_rate_hz,
        writer.capacity_blocks(),
        context.generation,
    );
    let result = decode_music_segments(
        path,
        cut,
        looping,
        control,
        writer,
        context,
        &mut backpressure,
    );
    // Completion releases a short prefix or an empty pending generation even
    // if no output block adopted its rate/pitch change. Preserve decode errors.
    control.complete(writer);
    result
}

#[allow(clippy::too_many_arguments)]
fn decode_music_segments(
    path: PathBuf,
    cut: Cut,
    looping: bool,
    control: &MusicControl,
    writer: &mut MusicBlockWriter,
    context: MusicDecodeContext,
    backpressure: &mut MusicBackpressure,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let MusicControl {
        stop_signal: stop,
        rate_bits,
        preserve_pitch,
        generation,
        completed: _,
        wake: _,
    } = control;
    let opened = decode::open_file(&path, context.decode_options)?;
    let mut reader = opened.reader;
    let in_ch = opened.channels;
    let in_hz = opened.sample_rate_hz;

    let out_ch = context.output.channels;
    let out_hz = context.output.sample_rate_hz;
    let is_ogg_stream = matches!(&reader, decode::Reader::Ogg(_));

    debug!(
        "Music decode start: {:?} ({} ch @ {} Hz) -> output {} ch @ {} Hz (rate x{}, preserve_pitch={}).",
        path,
        in_ch,
        in_hz,
        out_ch,
        out_hz,
        f32::from_bits(rate_bits.load(Ordering::Relaxed)),
        preserve_pitch.load(Ordering::Relaxed),
    );

    if cut.start_sec < 0.0 {
        let rate = f32::from_bits(rate_bits.load(Ordering::Relaxed));
        let (silence_frames, music_sec_per_frame) =
            lead_in_silence_timing(cut.start_sec, rate, out_hz);
        if silence_frames > 0 {
            let _ = push_silence(
                writer,
                silence_frames,
                out_ch,
                cut.start_sec,
                music_sec_per_frame,
                control,
                backpressure,
            )?;
        }
    }

    let mut stages = MusicStages::new(in_ch, in_hz, out_hz);
    let mut out_tmp = Vec::with_capacity(OUT_FRAMES_PER_CALL * out_ch);
    let mut pkt_buf = Vec::new();

    let mut output_generation;
    'main_loop: loop {
        // Load the generation before the settings it tags. Observing a newly
        // published generation therefore also observes the preceding setting
        // stores; new settings paired with an old generation are discarded.
        output_generation = generation.load(Ordering::Acquire);
        let mut current_rate_f32 = f32::from_bits(rate_bits.load(Ordering::Acquire));
        if !current_rate_f32.is_finite() || current_rate_f32 <= 0.0 {
            current_rate_f32 = 1.0;
        } else {
            current_rate_f32 = current_rate_f32.clamp(MIN_MUSIC_RATE, MAX_MUSIC_RATE);
        }
        let mut current_pp = preserve_pitch.load(Ordering::Acquire);
        stages.set_rate(current_rate_f32, current_pp)?;
        stages.reset();
        // SOLA emits its initial window at source spacing, so seek preroll
        // only scales with sample-rate conversion while stretching is active.
        let output_ratio = f64::from(out_hz)
            / f64::from(in_hz)
            / if current_pp && (current_rate_f32 - 1.0).abs() > RATE_EPS {
                1.0
            } else {
                f64::from(current_rate_f32)
            };

        let start_frame_f = (cut.start_sec * f64::from(in_hz)).max(0.0);
        let start_floor = start_frame_f.floor() as u64;
        // Keep short Vorbis cuts on the sequential path from the stream start.
        // This preserves the initial overlap history while bounding the extra
        // preview decoding to less than one second.
        let bypass_seek = is_ogg_stream && start_floor < u64::from(in_hz);
        let mut seek_ok = false;
        let mut seek_start_frame = 0u64;
        if start_floor > 0 && !bypass_seek {
            let seek_frame =
                start_floor.saturating_sub(deadlib_audio_core::ring::PREROLL_IN_FRAMES);
            // Validate the audible target too: pre-roll can begin before a hole
            // even when the requested cut lies inside unavailable audio.
            match reader
                .seek_frame_with_preroll(start_floor, deadlib_audio_core::ring::PREROLL_IN_FRAMES)
            {
                Ok(()) => {
                    seek_ok = true;
                    seek_start_frame = reader.current_frame();
                }
                Err(e) => {
                    warn!(
                        "Music seek failed for {path:?} at frame {seek_frame}; restarting from start: {e}"
                    );
                    let reopened = decode::open_file(&path, context.decode_options)?;
                    debug_assert_eq!(reopened.channels, in_ch);
                    debug_assert_eq!(reopened.sample_rate_hz, in_hz);
                    reader = reopened.reader;
                }
            }
        }

        let preroll_in_frames = seek_preroll_in_frames(seek_ok, start_floor, seek_start_frame);
        let mut preroll_out_frames: u64 = if preroll_in_frames > 0 {
            (preroll_in_frames as f64 * output_ratio).ceil() as u64
        } else {
            0
        };
        let first_input_frame = if seek_ok {
            seek_start_frame
        } else {
            start_floor
        };
        let fade_in_frames = secs_to_frames(cut.fade_in_sec, out_hz);
        let fade_out_frames = secs_to_frames(cut.fade_out_sec, out_hz);
        let mut frames_left_out: Option<u64> = if cut.length_sec.is_finite() {
            Some((cut.length_sec * f64::from(out_hz)).round().max(0.0) as u64)
        } else {
            None
        };
        let total_frames_target = frames_left_out;
        let fade_spec = if let Some(total) = total_frames_target {
            if fade_out_frames > 0 {
                let total = saturating_i64_from_u64(total);
                Some((
                    total.saturating_sub(saturating_i64_from_u64(fade_out_frames)),
                    total,
                ))
            } else if fade_in_frames > 0 {
                Some((saturating_i64_from_u64(fade_in_frames), 0))
            } else {
                None
            }
        } else if fade_in_frames > 0 {
            Some((saturating_i64_from_u64(fade_in_frames), 0))
        } else {
            None
        };

        let mut frames_emitted_total: u64 = 0;
        let mut next_music_output_sec =
            music_output_start_sec(seek_ok, seek_start_frame, cut.start_sec, in_hz);

        out_tmp.clear();
        pkt_buf.clear();
        let mut next_input_frame = if seek_ok { seek_start_frame } else { 0 };
        let mut pending_packet_start = None;
        // Only the unconfirmed remainder of one produced chunk is held in
        // out_tmp. Keep its original timing when later input makes it playable.
        let mut pending_output: Option<(f64, u64)> = None;
        let mut stages_have_input = false;

        loop {
            if stop.load(Ordering::Acquire) {
                break 'main_loop;
            }
            let packet_start = if let Some(start) = pending_packet_start.take() {
                // The old interval has drained. Recovered audio has its own
                // overlap/filter history and starts at its verified source time.
                stages.reset();
                stages_have_input = false;
                preroll_out_frames = 0;
                next_music_output_sec = first_input_frame.max(start) as f64 / f64::from(in_hz);
                Some(start)
            } else {
                reader.read_playback_packet_into(&mut pkt_buf)?
            };
            let eof = packet_start.is_none();
            let boundary = packet_start
                .filter(|&start| start != next_input_frame)
                .map(|start| {
                    // Retain the new packet while flushing only the healthy
                    // interval. Its timestamp must not label buffered old PCM.
                    pending_packet_start = Some(start);
                    let end = next_input_frame;
                    next_input_frame = start;
                    end as f64 / f64::from(in_hz)
                })
                .or_else(|| {
                    // A terminal tail may be declined without yielding a new
                    // packet. Drain only through the last actual source PCM.
                    (eof && reader.current_frame() > next_input_frame)
                        .then_some(next_input_frame as f64 / f64::from(in_hz))
                });
            let draining = eof || boundary.is_some();
            if draining {
                // A seek can clamp directly to EOF. With no source input,
                // resampler padding would invent both audio and a timing map.
                if stages_have_input {
                    stages.finish();
                }
            } else if pkt_buf.is_empty() {
                continue;
            } else {
                next_input_frame = packet_start.unwrap() + (pkt_buf.len() / in_ch) as u64;
            }
            let mut slice = if draining { &[][..] } else { &pkt_buf[..] };
            if !draining {
                let pkt_frames = (pkt_buf.len() / in_ch) as u64;
                // A source-clock jump can pass a cut which was being reached
                // by decoding from zero. Drop by source position, not PCM count.
                let to_drop_in = first_input_frame.saturating_sub(packet_start.unwrap());
                if to_drop_in >= pkt_frames {
                    continue;
                }
                let drop_samples = (to_drop_in as usize) * in_ch;
                slice = &pkt_buf[drop_samples..];
            }
            if !draining {
                // Load the generation before the settings it tags — see note above.
                output_generation = generation.load(Ordering::Acquire);
                let desired_rate = f32::from_bits(rate_bits.load(Ordering::Acquire));
                let mut desired_rate = if desired_rate.is_finite() && desired_rate > 0.0 {
                    desired_rate
                } else {
                    1.0
                };
                desired_rate = desired_rate.clamp(MIN_MUSIC_RATE, MAX_MUSIC_RATE);
                let desired_pp = preserve_pitch.load(Ordering::Acquire);
                let settings_changed =
                    (desired_rate - current_rate_f32).abs() > RATE_EPS || desired_pp != current_pp;
                if let Some((step, produced_generation)) = pending_output
                    && (produced_generation != output_generation || settings_changed)
                {
                    // A control can replace this stage with the direct path.
                    // Retire its held output with the same cut/source accounting
                    // as a superseded queued block, using the producing step.
                    let frames =
                        ((out_tmp.len() / out_ch) as u64).min(frames_left_out.unwrap_or(u64::MAX));
                    if let Some(left) = &mut frames_left_out {
                        *left -= frames;
                    }
                    frames_emitted_total = frames_emitted_total.saturating_add(frames);
                    next_music_output_sec = (frames as f64).mul_add(step, next_music_output_sec);
                    out_tmp.clear();
                    pending_output = None;
                    if matches!(frames_left_out, Some(0)) {
                        break;
                    }
                }
                if settings_changed {
                    let was_direct = stages.is_direct();
                    current_rate_f32 = desired_rate;
                    current_pp = desired_pp;
                    stages.set_rate(current_rate_f32, current_pp)?;
                    if !was_direct && stages.is_direct() {
                        // Retired buffered output can run ahead of this packet.
                        // Start direct PCM at its actual input position while
                        // preserving the initial cut's existing clock convention.
                        let slice_start =
                            packet_start.unwrap() + ((pkt_buf.len() - slice.len()) / in_ch) as u64;
                        next_music_output_sec = slice_start as f64 / f64::from(in_hz);
                    }
                }
            }
            if stages.is_direct() {
                if draining {
                    if eof {
                        break;
                    }
                    continue;
                }
                let music_sec_per_frame = 1.0 / f64::from(out_hz.max(1));
                let mut direct = slice;
                if preroll_out_frames > 0 {
                    let frames = direct.len() / in_ch;
                    let drop_frames = (preroll_out_frames as usize).min(frames);
                    let drop_samples = drop_frames * in_ch;
                    if drop_samples > 0 {
                        direct = &direct[drop_samples..];
                        preroll_out_frames = preroll_out_frames.saturating_sub(drop_frames as u64);
                        next_music_output_sec = (drop_frames as f64)
                            .mul_add(music_sec_per_frame, next_music_output_sec);
                    }
                }
                let mut finished = false;
                let frames = direct.len() / in_ch;
                if let Some(left) = &mut frames_left_out {
                    if *left == 0 {
                        direct = &[];
                        finished = true;
                    } else if (frames as u64) > *left {
                        direct = &direct[..(*left as usize) * in_ch];
                        *left = 0;
                        finished = true;
                    } else {
                        *left -= frames as u64;
                    }
                }
                if !direct.is_empty() {
                    let frames = (direct.len() / in_ch) as u64;
                    if in_ch == out_ch && fade_spec.is_none() {
                        frames_emitted_total = frames_emitted_total.saturating_add(frames);
                        next_music_output_sec = push_music_block(
                            writer,
                            direct,
                            out_ch,
                            MusicBlockTiming {
                                generation: output_generation,
                                music_start_sec: next_music_output_sec,
                                music_sec_per_frame,
                            },
                            control,
                            backpressure,
                        )?;
                    } else {
                        if in_ch == out_ch {
                            out_tmp.clear();
                            out_tmp.extend_from_slice(direct);
                        } else {
                            write_channel_mapped_i16(direct, in_ch, out_ch, &mut out_tmp);
                        }
                        if let Some(fade) = fade_spec {
                            apply_fade_envelope(&mut out_tmp, out_ch, frames_emitted_total, fade);
                        }
                        frames_emitted_total = frames_emitted_total.saturating_add(frames);
                        next_music_output_sec = push_music_block(
                            writer,
                            &out_tmp,
                            out_ch,
                            MusicBlockTiming {
                                generation: output_generation,
                                music_start_sec: next_music_output_sec,
                                music_sec_per_frame,
                            },
                            control,
                            backpressure,
                        )?;
                    }
                }
                if finished {
                    break;
                }
                continue;
            }
            if !draining {
                stages.push(slice);
                stages_have_input = true;
            }
            loop {
                let (music_sec_per_frame, block_generation, held) =
                    if let Some((step, tag)) = pending_output.take() {
                        (step, tag, true)
                    } else if let Some(step) = stages.pull(&mut out_tmp, out_ch)? {
                        (step, output_generation, false)
                    } else {
                        break;
                    };
                let produced_frames = out_tmp.len() / out_ch;
                if !held && preroll_out_frames > 0 {
                    let drop_frames = (preroll_out_frames as usize).min(produced_frames);
                    let drop_samples = drop_frames * out_ch;
                    if drop_samples > 0 {
                        drop_front_samples(&mut out_tmp, drop_samples);
                        preroll_out_frames = preroll_out_frames.saturating_sub(drop_frames as u64);
                        next_music_output_sec = (drop_frames as f64)
                            .mul_add(music_sec_per_frame, next_music_output_sec);
                    }
                }
                let available = out_tmp.len() / out_ch;
                let requested =
                    (available as u64).min(frames_left_out.unwrap_or(u64::MAX)) as usize;
                if !held && let Some(fade) = fade_spec {
                    // The envelope interpolates across the produced chunk.
                    // Apply it once before a timing hold splits that chunk.
                    apply_fade_envelope(
                        &mut out_tmp[..requested * out_ch],
                        out_ch,
                        frames_emitted_total,
                        fade,
                    );
                }
                let confirmed_end = boundary.or_else(|| {
                    (!draining && is_ogg_stream)
                        .then_some(next_input_frame as f64 / f64::from(in_hz))
                });
                let publish_frames = if let Some(end) = confirmed_end {
                    // A short SOLA onset can run ahead of received source time.
                    // Publish only whole confirmed intervals; later contiguous
                    // input releases the held remainder without changing PCM.
                    let confirmed = ((end - next_music_output_sec) / music_sec_per_frame)
                        .floor()
                        .max(0.0) as usize;
                    requested.min(confirmed)
                } else {
                    requested
                };
                let publish_samples = publish_frames * out_ch;
                if let Some(left) = &mut frames_left_out {
                    *left -= publish_frames as u64;
                }
                if publish_frames != 0 {
                    frames_emitted_total =
                        frames_emitted_total.saturating_add(publish_frames as u64);
                    next_music_output_sec = push_music_block(
                        writer,
                        &out_tmp[..publish_samples],
                        out_ch,
                        MusicBlockTiming {
                            generation: block_generation,
                            music_start_sec: next_music_output_sec,
                            music_sec_per_frame,
                        },
                        control,
                        backpressure,
                    )?;
                }
                if matches!(frames_left_out, Some(0)) {
                    break;
                }
                if publish_frames < available {
                    if !draining {
                        drop_front_samples(&mut out_tmp, publish_samples);
                        pending_output = Some((music_sec_per_frame, block_generation));
                    } else {
                        // The remaining mapped interval is unavailable. No old
                        // filter/window state crosses into the recovered input.
                        out_tmp.clear();
                    }
                    break;
                }
            }
            if eof || matches!(frames_left_out, Some(0)) {
                break;
            }
        }

        // An empty cut or a start beyond EOF never reaches push backpressure.
        // Reopening it cannot make progress and would spin until cancellation.
        if !looping || frames_emitted_total == 0 || stop.load(Ordering::Acquire) {
            break 'main_loop;
        }
        match decode::open_file(&path, context.decode_options) {
            Ok(reopened) => {
                debug!("Looping music: restarted {path:?}");
                reader = reopened.reader;
            }
            Err(_) => {
                warn!("Could not reopen audio stream for looping: {path:?}");
                break 'main_loop;
            }
        }
    }
    Ok(())
}

/// Decodes a resolved sound into retained samples matching the output format.
///
/// Call during preparation: this function performs I/O and allocates buffers.
/// Returns an error if decoding or resampling fails.
///
/// # Panics
///
/// Panics if an internal state invariant is violated.
pub fn load_and_resample_sfx(
    path: &Path,
    output: OutputFormat,
    options: decode::DecodeOptions,
) -> Result<Arc<[i16]>, Box<dyn std::error::Error + Send + Sync>> {
    let opened = decode::open_file(path, options)?;
    if let Some(samples) = opened.reader.try_load_parallel(options) {
        if opened.sample_rate_hz == output.sample_rate_hz {
            if opened.channels == output.channels {
                return Ok(samples);
            }
            let mut mapped = Vec::new();
            append_channel_mapped_i16(&samples, opened.channels, output.channels, &mut mapped);
            return Ok(Arc::from(mapped));
        }
        let mut chunks = samples.chunks(PLANAR_INPUT_CAP_FRAMES * opened.channels);
        return resample_sfx(
            opened.channels,
            opened.sample_rate_hz,
            opened.frames_total_hint,
            output,
            |packet| {
                let Some(chunk) = chunks.next() else {
                    return Ok(false);
                };
                packet.clear();
                packet.extend_from_slice(chunk);
                Ok(true)
            },
        );
    }
    let mut reader = opened.reader;
    resample_sfx(
        opened.channels,
        opened.sample_rate_hz,
        opened.frames_total_hint,
        output,
        |out| reader.read_dec_packet_into(out),
    )
}

/// Decodes bundled WAV bytes at preparation time and maps them to the output format.
pub fn load_and_resample_wav_sfx(
    bytes: &[u8],
    output: OutputFormat,
) -> Result<Arc<[i16]>, Box<dyn std::error::Error + Send + Sync>> {
    let mut reader = decode::wav::open_bytes(bytes)?;
    resample_sfx(
        reader.channels(),
        reader.sample_rate_hz(),
        Some(reader.frames_total()),
        output,
        |out| reader.read_dec_packet_into(out),
    )
}

// Decode directly into the final shared allocation when the bounded length hint
// is exact. Incorrect hints retain every sample through the collection fallback.
fn collect_same_format_sfx(
    output_capacity: usize,
    mut read_packet: impl FnMut(&mut Vec<i16>) -> Result<bool, Box<dyn std::error::Error + Send + Sync>>,
) -> Result<Arc<[i16]>, Box<dyn std::error::Error + Send + Sync>> {
    let mut packet = Vec::new();
    if output_capacity == 0 {
        let mut samples = Vec::new();
        while read_packet(&mut packet)? {
            samples.extend_from_slice(&packet);
        }
        return Ok(Arc::from(samples));
    }

    let mut samples = Arc::<[i16]>::new_uninit_slice(output_capacity);
    let destination = Arc::get_mut(&mut samples).expect("new sample allocation is uniquely owned");
    let mut written = 0;
    while read_packet(&mut packet)? {
        if packet.len() > destination.len() - written {
            let mut fallback = Vec::with_capacity(written.saturating_add(packet.len()));
            // SAFETY: only this prefix has been initialized by the copies below.
            // MaybeUninit<i16> has the same layout and alignment as i16, and the
            // Arc stays alive until the prefix has been copied into the Vec.
            let prefix =
                unsafe { std::slice::from_raw_parts(destination.as_ptr().cast::<i16>(), written) };
            fallback.extend_from_slice(prefix);
            drop(samples);
            fallback.extend_from_slice(&packet);
            while read_packet(&mut packet)? {
                fallback.extend_from_slice(&packet);
            }
            return Ok(Arc::from(fallback));
        }
        // SAFETY: the remaining-length check proves this entire destination
        // range is writable. The separately owned packet cannot overlap it.
        // No uninitialized element is exposed as an i16 before it is written.
        unsafe {
            std::ptr::copy_nonoverlapping(
                packet.as_ptr(),
                destination.as_mut_ptr().add(written).cast::<i16>(),
                packet.len(),
            );
        }
        written += packet.len();
    }
    if written == output_capacity {
        // SAFETY: every element was initialized, and EOF was observed after
        // filling the allocation, so later packets or errors are not skipped.
        return Ok(unsafe { samples.assume_init() });
    }
    // SAFETY: the same initialized-prefix invariant applies after a short EOF.
    // The uninitialized suffix is excluded, and the Arc owns the source until
    // Arc::from has copied that prefix into an exactly sized final allocation.
    let prefix = unsafe { std::slice::from_raw_parts(samples.as_ptr().cast::<i16>(), written) };
    Ok(Arc::from(prefix))
}

#[cfg(test)]
#[path = "stream/sfx_collect_tests.rs"]
mod sfx_collect_tests;

fn resample_sfx(
    in_ch: usize,
    in_hz: u32,
    frames_total_hint: Option<u64>,
    output: OutputFormat,
    mut read_packet: impl FnMut(&mut Vec<i16>) -> Result<bool, Box<dyn std::error::Error + Send + Sync>>,
) -> Result<Arc<[i16]>, Box<dyn std::error::Error + Send + Sync>> {
    let out_ch = output.channels;
    let out_hz = output.sample_rate_hz;
    let output_capacity = sfx_output_capacity(frames_total_hint, in_hz, output);

    if in_hz == out_hz {
        if in_ch == out_ch {
            return collect_same_format_sfx(output_capacity, read_packet);
        }
        let mut pkt_buf = Vec::new();
        let mut decoded_data = Vec::with_capacity(output_capacity);
        while read_packet(&mut pkt_buf)? {
            if !pkt_buf.is_empty() {
                append_channel_mapped_i16(&pkt_buf, in_ch, out_ch, &mut decoded_data);
            }
        }
        return Ok(Arc::from(decoded_data));
    }

    let ratio = f64::from(out_hz) / f64::from(in_hz);
    let mut resampler = new_resampler(ratio, 1.0, in_ch)?;

    let mut in_planar = PlanarAccum::new(in_ch, PLANAR_INPUT_CAP_FRAMES);
    let mut resample_out = vec![vec![0.0; resampler.output_frames_max()]; in_ch];
    let mut out_tmp = Vec::with_capacity(OUT_FRAMES_PER_CALL * out_ch);
    let mut pkt_buf = Vec::new();
    let mut resampled_data = Vec::with_capacity(output_capacity);
    let mut resampler_lead_frames = compat_lead_frames(ratio);

    while read_packet(&mut pkt_buf)? {
        if pkt_buf.is_empty() {
            continue;
        }
        in_planar.push_i16_interleaved(&pkt_buf, in_ch);
        loop {
            let need = resampler.input_frames_next();
            if in_planar.available_frames() < need {
                break;
            }
            let produced_frames = process_resampler(
                &mut resampler,
                &in_planar.channels,
                in_planar.start_frame,
                &mut resample_out,
            )?
            .1;
            in_planar.consume_frames(need);
            if produced_frames == 0 {
                break;
            }
            write_resampler_output(&resample_out, produced_frames, out_ch, &mut out_tmp);
            trim_resampler_lead(&mut out_tmp, out_ch, &mut resampler_lead_frames);
            resampled_data.extend_from_slice(&out_tmp);
        }
    }

    if !in_planar.is_empty() {
        let need = resampler.input_frames_next();
        let start = in_planar.start_frame;
        for channel in &mut in_planar.channels {
            channel.resize(start + need, 0.0);
        }
        let produced_frames = process_resampler(
            &mut resampler,
            &in_planar.channels,
            start,
            &mut resample_out,
        )?
        .1;
        if produced_frames > 0 {
            write_resampler_output(&resample_out, produced_frames, out_ch, &mut out_tmp);
            trim_resampler_lead(&mut out_tmp, out_ch, &mut resampler_lead_frames);
            resampled_data.extend_from_slice(&out_tmp);
        }
        in_planar.clear();
    }

    let need = resampler.input_frames_next();
    for channel in &mut in_planar.channels {
        channel.resize(need, 0.0);
    }
    let produced_frames =
        process_resampler(&mut resampler, &in_planar.channels, 0, &mut resample_out)?.1;
    if produced_frames > 0 {
        write_resampler_output(&resample_out, produced_frames, out_ch, &mut out_tmp);
        trim_resampler_lead(&mut out_tmp, out_ch, &mut resampler_lead_frames);
        resampled_data.extend_from_slice(&out_tmp);
    }
    Ok(Arc::from(resampled_data))
}

#[cfg(test)]
static MUSIC_CLOCK_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::{
        DecoderWake, MAX_SFX_PREALLOC_SAMPLES, MusicBackpressure, MusicControl, OutputFormat,
        lead_in_silence_timing, music_output_start_sec, push_music_block, seek_preroll_in_frames,
        sfx_output_capacity,
    };
    use deadlib_audio_core::{MusicBlockTiming, music_transport};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    const SAMPLE_RATE: u32 = 48_000;

    pub(super) fn control(generation: u64) -> MusicControl {
        MusicControl {
            stop_signal: AtomicBool::new(false),
            rate_bits: AtomicU32::new(1.0f32.to_bits()),
            preserve_pitch: AtomicBool::new(false),
            generation: AtomicU64::new(generation),
            completed: AtomicBool::new(false),
            wake: DecoderWake::new(),
        }
    }

    pub(super) struct TerminalWav(pub(super) std::path::PathBuf);

    impl TerminalWav {
        pub(super) fn new(actual_frames: u32, declared_frames: u32) -> Self {
            static NEXT_FILE: AtomicU64 = AtomicU64::new(0);
            let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "deadlib-terminal-playback-{}-{id}.wav",
                std::process::id()
            ));
            let size = declared_frames * 2;
            let mut bytes = Vec::with_capacity(44 + actual_frames as usize * 2);
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&(36 + size).to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
            bytes.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
            bytes.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
            bytes.extend_from_slice(b"\x02\0\x10\0data");
            bytes.extend_from_slice(&size.to_le_bytes());
            for _ in 0..actual_frames {
                bytes.extend_from_slice(&12_000_i16.to_le_bytes());
            }
            std::fs::write(&path, bytes).expect("write terminal playback fixture");
            Self(path)
        }
    }

    impl Drop for TerminalWav {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn partial_prefill_finalization_preserves_the_decode_error() {
        const GENERATION: u64 = 81;
        let wav = TerminalWav::new(4_096, 8_192);
        let (mut stream, _render) = music_transport(SAMPLE_RATE, 2);
        let control = control(GENERATION);
        let result = super::music_decoder_thread_loop(
            wav.0.clone(),
            super::Cut::default(),
            false,
            &control,
            &mut stream.writer,
            super::MusicDecodeContext {
                decode_options: Default::default(),
                output: OutputFormat {
                    sample_rate_hz: SAMPLE_RATE,
                    channels: 2,
                },
                generation: GENERATION,
            },
        );

        let error = result.expect_err("finalizing a valid prefix must not hide its decode error");
        assert_eq!(
            error
                .downcast_ref::<std::io::Error>()
                .map(std::io::Error::kind),
            Some(std::io::ErrorKind::UnexpectedEof)
        );
        assert_eq!(
            stream.writer.outstanding_blocks(),
            4_096 / deadlib_audio_core::ring::MUSIC_BLOCK_FRAMES
        );
    }

    #[test]
    fn looping_empty_cuts_finish_without_cancellation() {
        const TIMEOUT: Duration = Duration::from_secs(3);
        for (name, cut) in [
            (
                "zero length",
                super::Cut {
                    length_sec: 0.0,
                    ..super::Cut::default()
                },
            ),
            (
                "start after EOF",
                super::Cut {
                    start_sec: 2.0,
                    ..super::Cut::default()
                },
            ),
        ] {
            let wav = TerminalWav::new(32, 32);
            let (stream, _render) = music_transport(SAMPLE_RATE, 2);
            let control = Arc::new(control(82));
            let worker_control = Arc::clone(&control);
            let path = wav.0.clone();
            let thread = std::thread::spawn(move || {
                worker_control.wake.register_current();
                let mut writer = stream.writer;
                let result = super::music_decoder_thread_loop(
                    path,
                    cut,
                    true,
                    &worker_control,
                    &mut writer,
                    super::MusicDecodeContext {
                        decode_options: Default::default(),
                        output: OutputFormat {
                            sample_rate_hz: SAMPLE_RATE,
                            channels: 2,
                        },
                        generation: 82,
                    },
                );
                (writer, result)
            });

            // Wall-clock time only bounds a broken no-progress loop. On a
            // failure, cancel and reap the worker before making assertions.
            let deadline = Instant::now() + TIMEOUT;
            while !thread.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            let completed_without_cancel = thread.is_finished();
            if !completed_without_cancel {
                control.stop_signal.store(true, Ordering::Release);
                control.wake.notify();
                let cleanup_deadline = Instant::now() + TIMEOUT;
                while !thread.is_finished() && Instant::now() < cleanup_deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                if !thread.is_finished() {
                    // Do not turn a second cancellation defect into an
                    // unbounded join in the test process.
                    drop(thread);
                    panic!("{name}: decoder ignored cancellation after its completion deadline");
                }
            }
            let (writer, result) = thread.join().expect("decoder worker panicked");
            assert!(
                completed_without_cancel,
                "{name}: an empty looping segment required cancellation"
            );
            result.expect("an empty segment should terminate successfully");
            assert_eq!(
                writer.outstanding_blocks(),
                0,
                "{name}: queued unexpected audio"
            );
        }
    }

    #[test]
    fn seeked_map_starts_at_decoder_frame() {
        let sec = music_output_start_sec(true, 44_092, 1.0, 44_100);

        assert!((sec - (44_092.0 / 44_100.0)).abs() <= 1e-12);
    }

    #[test]
    fn preroll_drop_uses_actual_seek_distance() {
        assert_eq!(seek_preroll_in_frames(true, 44_100, 44_092), 8);
        assert_eq!(seek_preroll_in_frames(true, 44_100, 44_120), 0);
        assert_eq!(seek_preroll_in_frames(false, 44_100, 0), 0);
    }

    #[test]
    fn negative_lead_in_silence_scales_with_music_rate() {
        let (frames, music_sec_per_frame) = lead_in_silence_timing(-9.0, 1.5, SAMPLE_RATE);

        assert_eq!(frames, 6 * SAMPLE_RATE as usize);
        assert!((music_sec_per_frame - 1.5 / f64::from(SAMPLE_RATE)).abs() <= f64::EPSILON);
        assert!((frames as f64).mul_add(music_sec_per_frame, -9.0).abs() <= 1e-12);
    }

    #[test]
    fn common_lead_in_layouts_submit_without_allocator_work() {
        for channels in [1, 2, 3, 6, 8] {
            let generation = 7;
            let (mut stream, _render) = music_transport(SAMPLE_RATE, channels);
            let control = control(generation);
            let mut backpressure =
                MusicBackpressure::new(SAMPLE_RATE, stream.writer.capacity_blocks(), generation);
            super::perf_tests::allocations::assert_no_churn(|| {
                std::hint::black_box(
                    super::push_silence(
                        &mut stream.writer,
                        731,
                        channels,
                        -0.125,
                        1.2 / f64::from(SAMPLE_RATE),
                        &control,
                        &mut backpressure,
                    )
                    .unwrap(),
                );
            });
        }
    }

    #[test]
    fn sfx_capacity_scales_frame_hint_to_output_format() {
        assert_eq!(
            sfx_output_capacity(
                Some(44_100),
                44_100,
                OutputFormat {
                    sample_rate_hz: 48_000,
                    channels: 2,
                }
            ),
            96_000
        );
        assert_eq!(
            sfx_output_capacity(
                Some(1),
                44_100,
                OutputFormat {
                    sample_rate_hz: 48_000,
                    channels: 2,
                }
            ),
            4
        );
    }

    #[test]
    fn sfx_capacity_rejects_missing_or_unbounded_hints() {
        let output = OutputFormat {
            sample_rate_hz: 48_000,
            channels: 2,
        };
        assert_eq!(sfx_output_capacity(None, 44_100, output), 0);
        assert_eq!(
            sfx_output_capacity(Some(MAX_SFX_PREALLOC_SAMPLES as u64), 1, output),
            0
        );
    }

    #[test]
    fn generation_change_cancels_a_backpressured_block() {
        const CHANNELS: usize = 2;
        const GENERATION: u64 = 7;
        const SEC_PER_FRAME: f64 = 0.125;
        const TIMEOUT: Duration = Duration::from_secs(1);

        let (mut stream, _render) = music_transport(SAMPLE_RATE, CHANNELS);
        let full_block = vec![1; 256 * CHANNELS];
        let timing = MusicBlockTiming {
            generation: GENERATION,
            music_start_sec: 0.0,
            music_sec_per_frame: SEC_PER_FRAME,
        };
        let mut filled = 0;
        while stream.writer.try_push(&full_block, timing) != 0 {
            filled += 1;
        }
        assert!(filled > 0);

        let control = Arc::new(control(GENERATION));
        let entered = Arc::new(AtomicBool::new(false));
        let control_thread = Arc::clone(&control);
        let entered_thread = entered.clone();
        let mut writer = stream.writer;
        let thread = std::thread::spawn(move || {
            control_thread.wake.register_current();
            let mut backpressure =
                MusicBackpressure::new(SAMPLE_RATE, writer.capacity_blocks(), GENERATION);
            entered_thread.store(true, Ordering::Release);
            let result = push_music_block(
                &mut writer,
                &[7, 8],
                CHANNELS,
                MusicBlockTiming {
                    generation: GENERATION,
                    music_start_sec: 3.25,
                    music_sec_per_frame: SEC_PER_FRAME,
                },
                &control_thread,
                &mut backpressure,
            );
            (writer, result)
        });

        while !entered.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(2));
        control.generation.store(GENERATION + 1, Ordering::Release);
        control.wake.notify();
        let deadline = Instant::now() + TIMEOUT;
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::yield_now();
        }
        if !thread.is_finished() {
            control.stop_signal.store(true, Ordering::Release);
            control.wake.notify();
        }
        let (_writer, result) = thread.join().expect("producer did not panic");
        assert!(
            Instant::now() < deadline,
            "generation reset did not unblock producer"
        );
        let next_sec = result.expect("canceling a stale block succeeds");
        assert_eq!(next_sec.to_bits(), (3.25 + SEC_PER_FRAME).to_bits());
    }

    #[test]
    fn generation_transition_can_use_reserved_pool_blocks() {
        const CHANNELS: usize = 2;
        const OLD_GENERATION: u64 = 11;
        const NEW_GENERATION: u64 = 12;
        let (mut stream, _render) = music_transport(SAMPLE_RATE, CHANNELS);
        let mut backpressure =
            MusicBackpressure::new(SAMPLE_RATE, stream.writer.capacity_blocks(), OLD_GENERATION);
        let control = control(NEW_GENERATION);
        let samples = vec![1; deadlib_audio_core::ring::MUSIC_BLOCK_FRAMES * CHANNELS];
        let old_timing = MusicBlockTiming {
            generation: OLD_GENERATION,
            music_start_sec: 0.0,
            music_sec_per_frame: 1.0 / f64::from(SAMPLE_RATE),
        };
        for _ in 0..backpressure.high_blocks {
            assert_ne!(stream.writer.try_push(&samples, old_timing), 0);
        }
        assert_eq!(stream.writer.outstanding_blocks(), backpressure.high_blocks);

        let started = Instant::now();
        let next = push_music_block(
            &mut stream.writer,
            &samples,
            CHANNELS,
            MusicBlockTiming {
                generation: NEW_GENERATION,
                music_start_sec: 1.0,
                music_sec_per_frame: 1.0 / f64::from(SAMPLE_RATE),
            },
            &control,
            &mut backpressure,
        )
        .expect("transition push succeeds");

        assert!(started.elapsed() < Duration::from_millis(20));
        assert_eq!(
            stream.writer.outstanding_blocks(),
            backpressure.high_blocks + 1
        );
        assert!(next > 1.0);
    }

    #[test]
    fn live_transition_waits_for_render_drain_before_steady_pacing() {
        const CHANNELS: usize = 2;
        const OLD_GENERATION: u64 = 31;
        const NEW_GENERATION: u64 = 32;
        let (mut stream, _render) = music_transport(SAMPLE_RATE, CHANNELS);
        let control = control(NEW_GENERATION);
        let mut backpressure =
            MusicBackpressure::new(SAMPLE_RATE, stream.writer.capacity_blocks(), OLD_GENERATION);
        let samples = vec![
            1;
            backpressure.transition_prefill_blocks
                * deadlib_audio_core::ring::MUSIC_BLOCK_FRAMES
                * CHANNELS
        ];

        push_music_block(
            &mut stream.writer,
            &samples,
            CHANNELS,
            MusicBlockTiming {
                generation: NEW_GENERATION,
                music_start_sec: 0.0,
                music_sec_per_frame: 1.0 / f64::from(SAMPLE_RATE),
            },
            &control,
            &mut backpressure,
        )
        .expect("transition prefill publishes");

        assert!(backpressure.transition_ready);
        assert!(backpressure.await_render_drain);
        assert!(backpressure.transition);
        assert!(stream.writer.outstanding_blocks() < backpressure.high_blocks);
        assert_ne!(stream.writer.render_drained_generation(), NEW_GENERATION);
    }

    #[test]
    fn watermarks_leave_at_least_190_ms_transition_reserve() {
        for sample_rate_hz in [44_100, 48_000, 96_000] {
            let (stream, _render) = music_transport(sample_rate_hz, 8);
            let backpressure =
                MusicBackpressure::new(sample_rate_hz, stream.writer.capacity_blocks(), 1);
            let reserve_frames = (backpressure.capacity_blocks - backpressure.high_blocks)
                * deadlib_audio_core::ring::MUSIC_BLOCK_FRAMES;
            assert!(
                reserve_frames * 1_000 >= sample_rate_hz as usize * 190,
                "{sample_rate_hz} Hz reserve was only {reserve_frames} frames"
            );
        }
    }
}

#[cfg(test)]
mod perf_tests;
