use crate::position::{
    MusicStartReport, finish_scheduled_start, music_start_target,
    publish_callback_window_start_nanos_with_device_clock,
};
use crate::ring::{AudioRenderHandle, MusicBlock};
use crate::{
    ActiveSfx, MAX_ACTIVE_SFX, MixControls, MusicMapSeg, QueuedSfx,
    f32_to_i16, i16_to_f32, mark_music_track_started, mix_active_sfx, music_gain_snap_generation,
    music_map_generation, music_target_gain, music_total_frames, music_track_active_relaxed,
    music_track_has_started, music_track_start_frame, note_timing_diag_callback_gap,
    publish_callback_window_end, push_queued_sfx,
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderReport {
    pub output_underrun: bool,
    pub callback_gap_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallbackInfo {
    /// Native monotonic host time at which this buffer's first frame is played.
    /// Backends that cannot observe playback directly supply an estimated time.
    /// Zero means no playback timestamp is available for this buffer yet.
    pub anchor_nanos: u64,
}

pub enum OutputBufferMut<'a> {
    I16(&'a mut [i16]),
    F32(&'a mut [f32]),
}

pub struct RenderState {
    transport: AudioRenderHandle,
    controls: Arc<MixControls>,
    device_channels: usize,
    mix_f32: Vec<f32>,
    active_sfx: Vec<ActiveSfx>,
    active_music: Option<MusicBlock>,
    active_sample: usize,
    /// Last consumed music endpoint, also valid when a pause begins at a block boundary.
    music_cursor: Option<(u64, f64)>,
    music_map_generation: u64,
    acknowledged_music_generation: Option<u64>,
    stale_blocks_left: usize,
    /// Current music gain as seen by the mixer. Ramps toward the shared music
    /// gain target over [`MUSIC_GAIN_RAMP_FRAMES`] frames so asynchronous
    /// `ReplayGain` results do not produce an audible step.
    music_gain_current: f32,
    /// Gain snap generation last observed; when it changes, the mixer snaps
    /// `music_gain_current` straight to the target instead of ramping.
    music_gain_snap_seen: u64,
    /// Playback time and stream position of the current callback's first frame.
    callback_anchor_nanos: u64,
    callback_base_frames: u64,
    anchor_seen: bool,
    /// Scheduled start being waited for, the frames already dropped because it
    /// is late, and the frames held while no playback time was ever available.
    start_target: u64,
    start_skipped: u64,
    start_unanchored: u64,
}

/// What a callback chunk does while a scheduled start is pending.
enum ScheduledStart {
    /// Output silence and keep the music.
    Hold,
    /// Start the music this many frames into the chunk.
    At(usize),
}

/// Number of device frames over which the music gain ramps when the target
/// changes. 4000 frames is about 83 ms at 48 kHz and about 91 ms at 44.1 kHz:
/// fast enough to feel instantaneous, slow enough to eliminate the click/step
/// that an atomic gain swap would produce.
const MUSIC_GAIN_RAMP_FRAMES: f32 = 4000.0;
const MUSIC_GAIN_MAX_STEP: f32 = 1.0 / MUSIC_GAIN_RAMP_FRAMES;
const MIX_CHUNK_FRAMES: usize = 2048;
#[inline(always)]
fn advance_gain(current: &mut f32, target: f32) -> bool {
    let diff = target - *current;
    if diff.abs() <= MUSIC_GAIN_MAX_STEP {
        *current = target;
        true
    } else {
        *current = diff.signum().mul_add(MUSIC_GAIN_MAX_STEP, *current);
        false
    }
}

fn convert_music_samples(
    src: &[i16],
    dst: &mut [f32],
    channels: usize,
    music_vol: f32,
    target_gain: f32,
    current_gain: &mut f32,
) {
    if channels == 2
        && *current_gain != target_gain
        && (target_gain - *current_gain).abs()
            <= MUSIC_GAIN_MAX_STEP * (src.len().min(dst.len()) / 2) as f32
    {
        // Only split callbacks whose ramp is close to settling. Check every 64
        // frames, then convert the settled tail in one constant-gain chunk.
        let samples = src.len().min(dst.len()) / 2 * 2;
        let mut start = 0;
        while start < samples {
            let end = if *current_gain == target_gain {
                samples
            } else {
                (start + 128).min(samples)
            };
            convert_music_chunk(
                &src[start..end],
                &mut dst[start..end],
                channels,
                music_vol,
                target_gain,
                current_gain,
            );
            start = end;
        }
    } else {
        convert_music_chunk(src, dst, channels, music_vol, target_gain, current_gain);
    }
}

fn convert_music_chunk(
    src: &[i16],
    dst: &mut [f32],
    channels: usize,
    music_vol: f32,
    target_gain: f32,
    current_gain: &mut f32,
) {
    if *current_gain == target_gain {
        let scale = music_vol * target_gain;
        if (scale.abs() >= f32::MIN_POSITIVE * 32768.0 && scale.is_finite()) || scale == 0.0 {
            // Dividing the gain by 32768 is exact above this bound. Fold PCM
            // normalization into it once; keep the original order near underflow.
            // Signed zero must still multiply each sample to preserve its sign.
            let pcm_scale = scale / 32768.0;
            for (dst, &src) in dst.iter_mut().zip(src) {
                *dst = f32::from(src) * pcm_scale;
            }
            return;
        }
        for (dst, &src) in dst.iter_mut().zip(src) {
            *dst = i16_to_f32(src) * scale;
        }
        return;
    }
    if channels == 2 {
        let src_frames = src.as_chunks::<2>().0;
        let dst_frames = dst.as_chunks_mut::<2>().0;
        for (src_frame, dst_frame) in src_frames.iter().zip(dst_frames) {
            advance_gain(current_gain, target_gain);
            let scale = music_vol * *current_gain;
            dst_frame[0] = i16_to_f32(src_frame[0]) * scale;
            dst_frame[1] = i16_to_f32(src_frame[1]) * scale;
        }
        return;
    }
    for (src_frame, dst_frame) in src
        .chunks_exact(channels)
        .zip(dst.chunks_exact_mut(channels))
    {
        advance_gain(current_gain, target_gain);
        let scale = music_vol * *current_gain;
        for (dst, &src) in dst_frame.iter_mut().zip(src_frame) {
            *dst = i16_to_f32(src) * scale;
        }
    }
}

#[inline]
fn write_i16_samples(src: &[f32], dst: &mut [i16], has_audio: bool) {
    if !has_audio {
        dst.fill(0);
        return;
    }
    for (dst, &src) in dst.iter_mut().zip(src) {
        *dst = f32_to_i16(src);
    }
}

impl RenderState {
    pub fn new(
        transport: AudioRenderHandle,
        controls: Arc<MixControls>,
        device_channels: usize,
    ) -> Self {
        let capacity_blocks = transport.capacity_blocks();
        Self {
            transport,
            controls,
            device_channels,
            mix_f32: vec![0.0; MIX_CHUNK_FRAMES * device_channels.max(1)],
            active_sfx: Vec::with_capacity(MAX_ACTIVE_SFX),
            active_music: None,
            active_sample: 0,
            music_cursor: None,
            music_map_generation: music_map_generation(),
            acknowledged_music_generation: None,
            stale_blocks_left: capacity_blocks,
            music_gain_current: music_target_gain(),
            music_gain_snap_seen: music_gain_snap_generation(),
            callback_anchor_nanos: 0,
            callback_base_frames: 0,
            anchor_seen: false,
            start_target: 0,
            start_skipped: 0,
            start_unanchored: 0,
        }
    }

    #[inline(always)]
    fn begin_callback_nanos(
        &mut self,
        anchor_nanos: u64,
        device_correlated: bool,
    ) -> (u64, u64) {
        self.stale_blocks_left = self.transport.capacity_blocks();
        let track_active = music_track_active_relaxed();
        self.refresh_music_generation(!track_active);
        if !track_active {
            let _ = self.recycle_active();
        }
        let total_before = music_total_frames();
        self.callback_anchor_nanos = anchor_nanos;
        self.callback_base_frames = total_before;
        self.anchor_seen |= anchor_nanos != 0;
        let callback_gap_ns =
            note_timing_diag_callback_gap(anchor_nanos).unwrap_or_default();
        publish_callback_window_start_nanos_with_device_clock(
            total_before,
            anchor_nanos,
            device_correlated,
        );
        (total_before, callback_gap_ns)
    }

    #[inline(always)]
    fn recycle_active(&mut self) -> bool {
        let Some(block) = self.active_music.take() else {
            self.active_sample = 0;
            return true;
        };
        match self.transport.recycle_block(block) {
            Ok(()) => {
                self.active_sample = 0;
                true
            }
            Err(block) => {
                // Never free a pooled allocation on the realtime thread. A
                // full recycle queue violates ownership conservation, so keep
                // the block and retry on the next callback.
                self.active_music = Some(block);
                false
            }
        }
    }

    #[inline(always)]
    fn refresh_music_generation(&mut self, allow_unpublished: bool) {
        let target_generation = music_map_generation();
        if target_generation != self.music_map_generation
            && (allow_unpublished || self.transport.published_generation() == target_generation)
        {
            self.music_map_generation = target_generation;
        }
    }

    fn load_music_block(&mut self) -> bool {
        loop {
            self.refresh_music_generation(false);
            if let Some(block) = &self.active_music {
                let exhausted = self.active_sample >= block.samples().len();
                if !exhausted && block.timing().generation == self.music_map_generation {
                    let generation = self.music_map_generation;
                    if self.acknowledged_music_generation != Some(generation) {
                        // All preceding stale blocks were recycled before this
                        // matching block was reached. Publish that fact after
                        // the recycle queue ownership transfers.
                        self.transport.acknowledge_generation_drained(generation);
                        self.acknowledged_music_generation = Some(generation);
                    }
                    return true;
                }
                let target_generation = music_map_generation();
                if !exhausted && block.timing().generation == target_generation {
                    // The producer may still be filling the transition batch.
                    // Retain its first block until readiness is published; do
                    // not recycle usable target audio as if it were stale.
                    return false;
                }
                if !exhausted {
                    if self.stale_blocks_left == 0 {
                        return false;
                    }
                    self.stale_blocks_left -= 1;
                }
                if !self.recycle_active() {
                    return false;
                }
            }
            let Some(block) = self.transport.pop_block() else {
                return false;
            };
            self.active_music = Some(block);
            self.active_sample = 0;
        }
    }

    fn schedule_start(&mut self, target: u64, total_before: u64, frames: usize) -> ScheduledStart {
        if target != self.start_target {
            self.start_target = target;
            self.start_skipped = 0;
            self.start_unanchored = 0;
        }
        // The decoder has not taken the play command yet. Blocks loaded now
        // would be recycled by the next callback.
        if !music_track_active_relaxed() {
            return ScheduledStart::Hold;
        }
        let rate = u64::from(self.transport.sample_rate_hz());
        // Loading discards stale audio and lets the decoder prefill.
        let ready = self.load_music_block();
        if self.callback_anchor_nanos == 0 {
            self.start_unanchored += frames as u64;
            if self.anchor_seen || self.start_unanchored < rate || !ready {
                return ScheduledStart::Hold;
            }
            finish_scheduled_start(None);
            return ScheduledStart::At(0);
        }
        let offset = total_before.saturating_sub(self.callback_base_frames);
        let chunk_nanos = self.callback_anchor_nanos + offset * 1_000_000_000 / rate;
        let delta = i128::from(target) - i128::from(chunk_nanos);
        let delta_frames = (delta * i128::from(rate) + 500_000_000).div_euclid(1_000_000_000);
        if delta_frames >= frames as i128 {
            return ScheduledStart::Hold;
        }
        let lead = delta_frames.max(0) as usize;
        let late = u64::try_from(-delta_frames).unwrap_or(0);
        let channels = self.device_channels.max(1);
        while self.start_skipped < late && self.load_music_block() {
            let Some(active) = self.active_music.as_ref() else {
                break;
            };
            let available = (active.samples().len() - self.active_sample) / channels;
            let drop = (late - self.start_skipped).min(available as u64);
            let exhausted = drop == available as u64;
            self.active_sample += drop as usize * channels;
            self.start_skipped += drop;
            if exhausted && !self.recycle_active() {
                break;
            }
        }
        if self.start_skipped < late || !self.load_music_block() {
            return ScheduledStart::Hold;
        }
        let start_frames_nanos = (lead as u64) * 1_000_000_000 / rate;
        let skipped_nanos = self.start_skipped * 1_000_000_000 / rate;
        finish_scheduled_start(Some(MusicStartReport {
            start_nanos: (chunk_nanos + start_frames_nanos).saturating_sub(skipped_nanos),
            skipped_frames: self.start_skipped,
        }));
        ScheduledStart::At(lead)
    }

    fn mix_music<const DIRECT_PCM: bool, const MUTED: bool>(
        &mut self,
        mix_f32: &mut [f32],
        pcm: &mut [i16],
        total_before: u64,
        music_vol: f32,
        target_gain: f32,
    ) -> usize {
        debug_assert!(
            !MUTED || self.music_is_muted((music_vol, target_gain)),
            "muted music requires finite positive gain state"
        );
        let len = if DIRECT_PCM { pcm.len() } else { mix_f32.len() };
        let channels = self.device_channels.max(1);
        let frames = len / channels;
        if self.controls.stream_paused() {
            // Inspect the next block so generation changes still discard stale
            // audio, but retain its sample cursor until music is resumed.
            if self.load_music_block() {
                let active = self.active_music.as_ref().unwrap();
                let timing = active.timing();
                self.music_cursor = Some((
                    timing.generation,
                    ((self.active_sample / channels) as f64)
                        .mul_add(timing.music_sec_per_frame, timing.music_start_sec),
                ));
            }
            if DIRECT_PCM {
                pcm.fill(0);
            } else {
                mix_f32.fill(0.0);
            }
            if let Some((generation, seconds)) = self.music_cursor
                && generation == self.music_map_generation
            {
                mark_music_track_started(total_before);
                self.transport.push_played(
                    generation,
                    MusicMapSeg {
                        stream_frame_start: total_before.saturating_sub(music_track_start_frame())
                            as i64,
                        frames: frames as i64,
                        music_start_sec: seconds,
                        music_sec_per_frame: 0.0,
                    },
                );
            }
            // Intentional silence is not an output underrun. Sound effects are
            // mixed separately and keep advancing on the device timeline.
            return len;
        }
        let mut track_frame_start = None;
        let mut frame = 0;
        let target = music_start_target();
        if target != 0 && !music_track_has_started() {
            match self.schedule_start(target, total_before, frames) {
                ScheduledStart::Hold => {
                    if DIRECT_PCM {
                        pcm.fill(0);
                    } else {
                        mix_f32.fill(0.0);
                    }
                    // Intentional silence is not an output underrun.
                    return len;
                }
                ScheduledStart::At(lead) => {
                    if DIRECT_PCM {
                        pcm[..lead * channels].fill(0);
                    } else {
                        mix_f32[..lead * channels].fill(0.0);
                    }
                    mark_music_track_started(total_before + lead as u64);
                    // The first played span starts at track frame zero.
                    track_frame_start = Some(-(lead as i64));
                    frame = lead;
                }
            }
        }
        while frame < frames && self.load_music_block() {
            let Some(active) = self.active_music.as_ref() else {
                break;
            };
            let timing = active.timing();
            let available_frames = (active.samples().len() - self.active_sample) / channels;
            let take = available_frames.min(frames - frame);
            let track_frame_start = *track_frame_start.get_or_insert_with(|| {
                mark_music_track_started(total_before);
                total_before.saturating_sub(music_track_start_frame()) as i64
            });
            let block_frame = self.active_sample / channels;
            let consumed = take * channels;
            let dst_start = frame * channels;
            let src = &active.samples()[self.active_sample..self.active_sample + consumed];
            if DIRECT_PCM {
                if !MUTED {
                    debug_assert!(
                        music_vol * target_gain == 1.0 && self.music_gain_current == target_gain,
                        "direct PCM requires unity gain"
                    );
                    pcm[dst_start..dst_start + consumed].copy_from_slice(src);
                }
            } else if MUTED {
                // Positive gains leave zero's sign determined by source and volume.
                for (dst, &src) in mix_f32[dst_start..dst_start + consumed].iter_mut().zip(src) {
                    *dst = f32::from(src) * music_vol;
                }
            } else {
                convert_music_samples(
                    src,
                    &mut mix_f32[dst_start..dst_start + consumed],
                    channels,
                    music_vol,
                    target_gain,
                    &mut self.music_gain_current,
                );
            }
            self.transport.push_played(
                timing.generation,
                MusicMapSeg {
                    stream_frame_start: track_frame_start + frame as i64,
                    frames: take as i64,
                    music_start_sec: (block_frame as f64)
                        .mul_add(timing.music_sec_per_frame, timing.music_start_sec),
                    music_sec_per_frame: timing.music_sec_per_frame,
                },
            );
            self.active_sample += consumed;
            self.music_cursor = Some((
                timing.generation,
                ((block_frame + take) as f64)
                    .mul_add(timing.music_sec_per_frame, timing.music_start_sec),
            ));
            frame += take;
            let exhausted = self.active_sample == active.samples().len();
            if exhausted && !self.recycle_active() {
                break;
            }
        }
        if self.music_gain_current != target_gain {
            // Muted samples do not depend on gain magnitude. Advance the same
            // sequential ramp once per frame after traversing their blocks.
            for _ in (if MUTED { 0 } else { frame })..frames {
                if advance_gain(&mut self.music_gain_current, target_gain) {
                    break;
                }
            }
        }
        let popped_samples = frame * channels;
        if DIRECT_PCM {
            pcm[if MUTED { 0 } else { popped_samples }..].fill(0);
        } else {
            mix_f32[popped_samples..].fill(0.0);
        }
        popped_samples
    }

    fn queue_sfx<I>(&mut self, queued_sfx: I)
    where
        I: IntoIterator<Item = QueuedSfx>,
    {
        for new_sfx in queued_sfx {
            push_queued_sfx(&mut self.active_sfx, new_sfx, &self.controls);
        }
    }

    #[cfg(test)]
    fn mix_f32_buffer(&mut self, total_before: u64, len: usize) -> (usize, bool) {
        debug_assert!(len <= self.mix_f32.len());
        let levels = self.music_levels();
        let mut mix_f32 = std::mem::take(&mut self.mix_f32);
        let result = self.mix_f32_buffer_into(total_before, &mut mix_f32[..len], levels);
        self.mix_f32 = mix_f32;
        result
    }

    #[inline]
    fn music_levels(&mut self) -> (f32, f32) {
        let stream_gain = self.controls.stream_gain();
        let snap_gen = music_gain_snap_generation();
        if snap_gen != self.music_gain_snap_seen {
            self.music_gain_current = music_target_gain();
            self.music_gain_snap_seen = snap_gen;
        }
        (stream_gain, music_target_gain())
    }

    #[inline]
    fn music_is_muted(&self, (volume, target): (f32, f32)) -> bool {
        volume == 0.0
            && self.music_gain_current.is_finite()
            && self.music_gain_current >= 0.0
            && target.is_finite()
            && target > 0.0
    }

    fn mix_f32_buffer_into(
        &mut self,
        total_before: u64,
        mix_f32: &mut [f32],
        (stream_gain, target_gain): (f32, f32),
    ) -> (usize, bool) {
        // Stereo ramps already overlap sample conversion with gain updates.
        let popped = if self.music_is_muted((stream_gain, target_gain))
            && (self.device_channels != 2 || self.music_gain_current == target_gain)
        {
            self.mix_music::<false, true>(mix_f32, &mut [], total_before, stream_gain, target_gain)
        } else {
            self.mix_music::<false, false>(mix_f32, &mut [], total_before, stream_gain, target_gain)
        };

        let mixed_sfx = mix_active_sfx(
            &mut self.active_sfx,
            mix_f32,
            total_before,
            self.device_channels.max(1),
            &self.controls,
        );

        (popped, mixed_sfx)
    }

    fn render_f32_chunks<I>(&mut self, out: &mut [f32], total_before: u64, queued_sfx: I) -> usize
    where
        I: IntoIterator<Item = QueuedSfx>,
    {
        self.queue_sfx(queued_sfx);
        let chunk_samples = self.mix_f32.len();
        let mut popped_samples = 0;
        let mut mixed_sfx = false;
        for (chunk, out_chunk) in out.chunks_mut(chunk_samples).enumerate() {
            let chunk_total = total_before + (chunk * MIX_CHUNK_FRAMES) as u64;
            let levels = self.music_levels();
            let (popped, chunk_mixed_sfx) =
                self.mix_f32_buffer_into(chunk_total, out_chunk, levels);
            mixed_sfx |= chunk_mixed_sfx;
            popped_samples += popped;
        }
        if mixed_sfx {
            for sample in out {
                *sample = sample.clamp(-1.0, 1.0);
            }
        }
        popped_samples
    }

    fn render_i16_chunks<I>(&mut self, out: &mut [i16], total_before: u64, queued_sfx: I) -> usize
    where
        I: IntoIterator<Item = QueuedSfx>,
    {
        self.queue_sfx(queued_sfx);
        let chunk_samples = self.mix_f32.len();
        let mut popped_samples = 0;
        for (chunk, out_chunk) in out.chunks_mut(chunk_samples).enumerate() {
            let chunk_total = total_before + (chunk * MIX_CHUNK_FRAMES) as u64;
            let chunk_len = out_chunk.len();
            let levels = self.music_levels();
            let muted = self.music_is_muted(levels);
            let popped = if self.active_sfx.is_empty()
                && (muted || (self.music_gain_current == levels.1 && levels.0 * levels.1 == 1.0))
            {
                if muted {
                    self.mix_music::<true, true>(
                        &mut [],
                        out_chunk,
                        chunk_total,
                        levels.0,
                        levels.1,
                    )
                } else {
                    self.mix_music::<true, false>(
                        &mut [],
                        out_chunk,
                        chunk_total,
                        levels.0,
                        levels.1,
                    )
                }
            } else {
                let mut mix_f32 = std::mem::take(&mut self.mix_f32);
                let (popped, mixed_sfx) =
                    self.mix_f32_buffer_into(chunk_total, &mut mix_f32[..chunk_len], levels);
                write_i16_samples(&mix_f32[..chunk_len], out_chunk, popped > 0 || mixed_sfx);
                self.mix_f32 = mix_f32;
                popped
            };
            popped_samples += popped;
        }
        popped_samples
    }

    #[inline(always)]
    fn finish_callback(
        &self,
        total_before: u64,
        emitted_samples: usize,
        popped_samples: usize,
    ) -> bool {
        let frames = emitted_samples
            .checked_div(self.device_channels)
            .unwrap_or(0);
        let output_underrun = music_track_active_relaxed()
            && music_track_has_started()
            && popped_samples < frames * self.device_channels;
        if frames > 0 {
            publish_callback_window_end(total_before, frames as u64);
        }
        output_underrun
    }

    pub fn render<I>(
        &mut self,
        output: OutputBufferMut<'_>,
        callback: CallbackInfo,
        queued_sfx: I,
    ) -> RenderReport
    where
        I: IntoIterator<Item = QueuedSfx>,
    {
        self.render_inner(output, callback, queued_sfx, false)
    }

    /// Render with an anchor correlated to a current device-position observation.
    /// The anchor must describe this packet's first frame on the nominal sample
    /// timeline. Position queries use this newest observation even while the
    /// packet is queued for future playback. Ordinary buffer estimates use `render`.
    pub fn render_with_device_clock<I>(
        &mut self,
        output: OutputBufferMut<'_>,
        callback: CallbackInfo,
        queued_sfx: I,
    ) -> RenderReport
    where
        I: IntoIterator<Item = QueuedSfx>,
    {
        self.render_inner(output, callback, queued_sfx, true)
    }

    fn render_inner<I>(
        &mut self,
        output: OutputBufferMut<'_>,
        callback: CallbackInfo,
        queued_sfx: I,
        device_correlated: bool,
    ) -> RenderReport
    where
        I: IntoIterator<Item = QueuedSfx>,
    {
        let (total_before, callback_gap_ns) =
            self.begin_callback_nanos(callback.anchor_nanos, device_correlated);
        let (emitted_samples, popped_samples) = match output {
            OutputBufferMut::I16(out) => {
                let len = out.len();
                (len, self.render_i16_chunks(out, total_before, queued_sfx))
            }
            OutputBufferMut::F32(out) => {
                let len = out.len();
                (len, self.render_f32_chunks(out, total_before, queued_sfx))
            }
        };
        RenderReport {
            output_underrun: self.finish_callback(total_before, emitted_samples, popped_samples),
            callback_gap_ns,
        }
    }
}

impl Drop for RenderState {
    fn drop(&mut self) {
        let _ = self.recycle_active();
    }
}

#[cfg(test)]
mod tests {
    use super::{MIX_CHUNK_FRAMES, MUSIC_GAIN_MAX_STEP, RenderState, write_i16_samples};
    use crate::ring::{
        AudioRenderHandle, MusicBlockTiming, MusicBlockWriter, PlayedMapReader, music_transport,
    };
    use crate::{
        MixBus, MixControls, QueuedSfx, activate_music_track,
        bump_music_map_generation, i16_to_f32, music_map_generation, music_track_start_frame,
        reset_music_target_gain, set_music_target_gain, snap_music_gain_generation,
        stop_music_track,
    };
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    const CHANNELS: usize = 2;
    const SAMPLE_RATE: u32 = 48_000;
    const EFFECT_BUS: MixBus = MixBus::new(0);
    const SEC_PER_FRAME: f64 = 1.0 / 48_000.0;
    static GLOBAL_AUDIO_STATE_BUSY: AtomicBool = AtomicBool::new(false);

    #[test]
    fn silent_i16_fast_path_matches_sample_conversion() {
        let src = [0.0f32; 33];
        let mut expected = [i16::MIN; 33];
        for (dst, &src) in expected.iter_mut().zip(&src) {
            *dst = crate::f32_to_i16(src);
        }
        let mut actual = [i16::MAX; 33];
        write_i16_samples(&src, &mut actual, false);
        assert_eq!(actual, expected);
    }

    #[test]
    fn silent_i16_callback_overwrites_the_whole_device_buffer() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let (_stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let mut render = test_render(render_handle);
        let mut output = vec![i16::MAX; MIX_CHUNK_FRAMES * CHANNELS + 17];

        let popped = render.render_i16_chunks(
            &mut output,
            music_track_start_frame(),
            std::iter::empty::<QueuedSfx>(),
        );

        assert_eq!(popped, 0);
        assert!(output.iter().all(|&sample| sample == 0));
    }

    #[test]
    fn regular_render_restores_buffer_timing_after_a_device_clock_render() {
        let _guard = GlobalAudioGuard::acquire();
        let (_stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let mut render = test_render(render_handle);
        let mut output = [0i16; 2_048];
        let callback = |anchor_nanos| super::CallbackInfo {
            anchor_nanos,
        };
        render.render(
            super::OutputBufferMut::I16(&mut output),
            callback(0),
            std::iter::empty::<QueuedSfx>(),
        );
        let before = crate::music_total_frames();
        let start = before - 512;
        render.render_with_device_clock(
            super::OutputBufferMut::I16(&mut output[..256]),
            callback(1_008_500_000),
            std::iter::empty::<QueuedSfx>(),
        );
        let (_, window) =
            crate::position::load_callback_clock_snapshot_now(|| 1_000_000_000);
        assert!(window.device_correlated);
        assert_eq!(window.total_frames, before + 128);
        let position = crate::position::stream_position_frames_from_window(
            SAMPLE_RATE,
            start,
            1_000_000_000,
            window,
        )
        .unwrap();
        assert!((position - 104.0).abs() < 1e-6);

        render.render(
            super::OutputBufferMut::I16(&mut output[..256]),
            callback(1_020_000_000),
            std::iter::empty::<QueuedSfx>(),
        );
        let (_, window) =
            crate::position::load_callback_clock_snapshot_now(|| 1_000_000_000);
        assert!(!window.device_correlated);
        assert_eq!(window.total_frames, before + 256);
        let position = crate::position::stream_position_frames_from_window(
            SAMPLE_RATE,
            start,
            1_000_000_000,
            window,
        )
        .unwrap();
        assert!((position - 417.391_304_347_826_06).abs() < 1e-6);
    }

    struct GlobalAudioGuard;

    impl GlobalAudioGuard {
        fn acquire() -> Self {
            while GLOBAL_AUDIO_STATE_BUSY
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
            {
                std::thread::yield_now();
            }
            Self
        }
    }

    impl Drop for GlobalAudioGuard {
        fn drop(&mut self) {
            GLOBAL_AUDIO_STATE_BUSY.store(false, Ordering::Release);
        }
    }

    fn reset_levels() {
        reset_music_target_gain();
    }

    fn test_render(render_handle: AudioRenderHandle) -> RenderState {
        RenderState::new(render_handle, Arc::new(MixControls::new()), CHANNELS)
    }

    fn push_all(
        writer: &mut MusicBlockWriter,
        samples: &[i16],
        generation: u64,
        start_frame: usize,
    ) {
        let mut offset = 0;
        while offset < samples.len() {
            let frame = start_frame + offset / CHANNELS;
            let pushed = writer.try_push(
                &samples[offset..],
                MusicBlockTiming {
                    generation,
                    music_start_sec: frame as f64 * SEC_PER_FRAME,
                    music_sec_per_frame: SEC_PER_FRAME,
                },
            );
            assert!(pushed > 0, "test transport has enough recycled blocks");
            offset += pushed;
        }
    }

    fn pop_map(played: &mut PlayedMapReader) -> (u64, crate::MusicMapSeg) {
        played.pop().expect("played timing span")
    }

    #[test]
    fn mixes_across_callback_and_block_boundaries() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let input: Vec<i16> = (0..300 * CHANNELS)
            .map(|sample| (sample as i32 * 97 % 60_000 - 30_000) as i16)
            .collect();
        push_all(&mut stream.writer, &input, generation, 0);
        let mut render = test_render(render_handle);
        let track_start = music_track_start_frame();

        let (popped, _) = render.mix_f32_buffer(track_start, 100 * CHANNELS);
        assert_eq!(popped, 100 * CHANNELS);
        for (&actual, &expected) in render.mix_f32.iter().zip(&input[..popped]) {
            assert_eq!(actual.to_bits(), i16_to_f32(expected).to_bits());
        }

        let (popped, _) = render.mix_f32_buffer(track_start + 100, 200 * CHANNELS);
        assert_eq!(popped, 200 * CHANNELS);
        for (&actual, &expected) in render.mix_f32.iter().zip(&input[200..600]) {
            assert_eq!(actual.to_bits(), i16_to_f32(expected).to_bits());
        }

        let expected = [(0, 100), (100, 156), (256, 44)];
        for (start, frames) in expected {
            let (tag, seg) = pop_map(&mut stream.played_map);
            assert_eq!(tag, generation);
            assert_eq!(seg.stream_frame_start, start);
            assert_eq!(seg.frames, frames);
            assert_eq!(
                seg.music_start_sec.to_bits(),
                (start as f64 * SEC_PER_FRAME).to_bits()
            );
            assert_eq!(seg.music_sec_per_frame.to_bits(), SEC_PER_FRAME.to_bits());
        }
        assert!(stream.played_map.pop().is_none());
    }

    #[test]
    fn music_pause_retains_samples_and_maps_silence_while_sfx_continue() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        for integer_output in [false, true] {
            for muted in [false, true] {
                let generation = music_map_generation();
                let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
                let input: Vec<i16> = (0..300 * CHANNELS).map(|i| i as i16 * 31).collect();
                push_all(&mut stream.writer, &input, generation, 0);
                let mut render = test_render(render_handle);
                let start = music_track_start_frame();
                render.mix_f32_buffer(start, 20 * CHANNELS);
                pop_map(&mut stream.played_map);
                let cursor = render.active_sample;
                render.controls.set_stream_paused(true);
                if muted {
                    render.controls.set_stream_gain(0.0);
                }
                let sfx = QueuedSfx {
                    data: Arc::from([8192; 8]),
                    bus: EFFECT_BUS,
                    generation: 0,
                    restart_slot: None,
                    pan: crate::SfxPan::Center,
                    target_stream_frame: 0,
                    voice: None,
                };
                if integer_output {
                    let mut out = [i16::MAX; 40];
                    assert_eq!(render.render_i16_chunks(&mut out, start + 20, [sfx]), 40);
                    assert_eq!(&out[..8], &[8192; 8]);
                    assert_eq!(&out[8..], &[0; 32]);
                    // This second buffer uses the direct PCM path without SFX.
                    assert_eq!(render.render_i16_chunks(&mut out, start + 40, []), 40);
                    assert_eq!(out, [0; 40]);
                } else {
                    let mut out = [f32::NAN; 40];
                    assert_eq!(render.render_f32_chunks(&mut out, start + 20, [sfx]), 40);
                    assert_eq!(&out[..8], &[0.25; 8]);
                    assert_eq!(&out[8..], &[0.0; 32]);
                    assert_eq!(render.render_f32_chunks(&mut out, start + 40, []), 40);
                    assert_eq!(out, [0.0; 40]);
                }
                assert_eq!(render.active_sample, cursor);
                for offset in [20, 40] {
                    let (tag, seg) = pop_map(&mut stream.played_map);
                    assert_eq!(tag, generation);
                    assert_eq!(seg.stream_frame_start, offset);
                    assert_eq!(seg.frames, 20);
                    assert_eq!(seg.music_start_sec, 20.0 * SEC_PER_FRAME);
                    assert_eq!(seg.music_sec_per_frame, 0.0);
                }
                assert!(!render.finish_callback(start + 20, 40, 40));
                render.controls.set_stream_paused(false);
                render.controls.set_stream_gain(1.0);
                let (popped, _) = render.mix_f32_buffer(start + 60, 280 * CHANNELS);
                assert_eq!(popped, 280 * CHANNELS);
                for (&actual, &expected) in render.mix_f32[..popped].iter().zip(&input[40..]) {
                    assert_eq!(actual, i16_to_f32(expected));
                }
                let (_, seg) = pop_map(&mut stream.played_map);
                assert_eq!(seg.stream_frame_start, 60);
                assert_eq!(seg.music_start_sec, 20.0 * SEC_PER_FRAME);
                assert_eq!(seg.music_sec_per_frame, SEC_PER_FRAME);
            }
        }
    }

    #[test]
    fn music_pause_handles_empty_queue_startup_and_generation_changes() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let mut render = test_render(render_handle);
        let start = music_track_start_frame();
        render.controls.set_stream_paused(true);
        render.mix_f32_buffer(start, 40);
        assert!(
            stream.played_map.pop().is_none(),
            "no invented music origin before decoding"
        );
        push_all(&mut stream.writer, &[1000; 40], generation, 0);
        render.mix_f32_buffer(start + 20, 40);
        assert_eq!(render.active_sample, 0);
        assert_eq!(pop_map(&mut stream.played_map).1.music_start_sec, 0.0);
        render.controls.set_stream_paused(false);
        render.mix_f32_buffer(start + 40, 40);
        pop_map(&mut stream.played_map);
        assert!(render.active_music.is_none());
        render.controls.set_stream_paused(true);
        render.mix_f32_buffer(start + 60, 40);
        let (_, seg) = pop_map(&mut stream.played_map);
        assert_eq!(seg.music_start_sec, 20.0 * SEC_PER_FRAME);
        assert_eq!(seg.music_sec_per_frame, 0.0);

        let next = bump_music_map_generation();
        push_all(&mut stream.writer, &[2000; 80], next, 100);
        stream.writer.publish_generation_ready(next);
        render.mix_f32_buffer(start + 80, 40);
        let (tag, seg) = pop_map(&mut stream.played_map);
        assert_eq!(tag, next);
        assert_eq!(seg.music_start_sec, 100.0 * SEC_PER_FRAME);
        assert_eq!(seg.music_sec_per_frame, 0.0);
        assert_eq!(render.active_sample, 0);
        render.controls.set_stream_paused(false);
        render.mix_f32_buffer(start + 100, 40);
        assert!(render.mix_f32[..40].iter().all(|&v| v == i16_to_f32(2000)));
    }

    #[test]
    fn callback_larger_than_scratch_buffer_is_chunked_without_data_loss() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let input: Vec<i16> = (0..3000 * CHANNELS)
            .map(|sample| (sample as i32 * 193 % 60_000 - 30_000) as i16)
            .collect();
        push_all(&mut stream.writer, &input, generation, 0);
        let mut render = test_render(render_handle);
        let mut output = vec![f32::NAN; input.len()];

        let popped = render.render_f32_chunks(
            &mut output,
            music_track_start_frame(),
            std::iter::empty::<crate::QueuedSfx>(),
        );

        assert_eq!(popped, input.len());
        for (&actual, &expected) in output.iter().zip(&input) {
            assert_eq!(actual.to_bits(), i16_to_f32(expected).to_bits());
        }
    }

    #[test]
    fn sfx_in_later_chunk_clamps_the_whole_f32_callback() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        set_music_target_gain(2.0);
        snap_music_gain_generation();
        let generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let input = vec![i16::MAX; 3000 * CHANNELS];
        push_all(&mut stream.writer, &input, generation, 0);
        let mut render = test_render(render_handle);
        let total_before = music_track_start_frame();
        let sfx = QueuedSfx {
            data: Arc::from([0, 0]),
            bus: EFFECT_BUS,
            generation: 0,
            restart_slot: None,
            pan: crate::SfxPan::Center,
            target_stream_frame: total_before + MIX_CHUNK_FRAMES as u64 + 5,
            voice: None,
        };
        let mut output = vec![f32::NAN; input.len()];

        let popped = render.render_f32_chunks(&mut output, total_before, [sfx]);

        assert_eq!(popped, input.len());
        assert!(output.iter().all(|&sample| sample == 1.0));
        reset_levels();
    }

    #[test]
    fn generation_reset_discards_active_and_queued_old_audio() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let old_generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let old = vec![11_000; 256 * CHANNELS];
        push_all(&mut stream.writer, &old, old_generation, 0);
        let mut render = test_render(render_handle);
        let track_start = music_track_start_frame();
        assert_eq!(
            render.mix_f32_buffer(track_start, 20 * CHANNELS).0,
            20 * CHANNELS
        );

        let new_generation = bump_music_map_generation();
        push_all(&mut stream.writer, &old, old_generation, 256);
        let new = vec![-7_000; 64 * CHANNELS];
        push_all(&mut stream.writer, &new, new_generation, 0);
        stream.writer.publish_generation_ready(new_generation);
        let (popped, _) = render.mix_f32_buffer(track_start + 20, 32 * CHANNELS);
        assert_eq!(popped, 32 * CHANNELS);
        for &actual in &render.mix_f32[..32 * CHANNELS] {
            assert_eq!(actual.to_bits(), i16_to_f32(-7_000).to_bits());
        }

        let (old_tag, old_seg) = pop_map(&mut stream.played_map);
        assert_eq!((old_tag, old_seg.frames), (old_generation, 20));
        let (new_tag, new_seg) = pop_map(&mut stream.played_map);
        assert_eq!((new_tag, new_seg.frames), (new_generation, 32));
        assert!(stream.played_map.pop().is_none());
    }

    #[test]
    fn generation_reset_keeps_old_audio_until_replacement_is_published() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let old_generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let old = vec![11_000; 128 * CHANNELS];
        push_all(&mut stream.writer, &old, old_generation, 0);
        let mut render = test_render(render_handle);
        let track_start = music_track_start_frame();

        let new_generation = bump_music_map_generation();
        let (popped, _) = render.mix_f32_buffer(track_start, 32 * CHANNELS);
        assert_eq!(popped, 32 * CHANNELS);
        assert!(
            render.mix_f32[..popped]
                .iter()
                .all(|sample| sample.to_bits() == i16_to_f32(11_000).to_bits())
        );

        let new = vec![-7_000; 64 * CHANNELS];
        push_all(&mut stream.writer, &new, new_generation, 0);
        stream.writer.publish_generation_ready(new_generation);
        let (popped, _) = render.mix_f32_buffer(track_start + 32, 32 * CHANNELS);
        assert_eq!(popped, 32 * CHANNELS);
        assert_eq!(stream.writer.render_drained_generation(), new_generation);
        assert!(
            render.mix_f32[..popped]
                .iter()
                .all(|sample| sample.to_bits() == i16_to_f32(-7_000).to_bits())
        );
    }

    #[test]
    fn target_block_is_retained_while_transition_batch_is_primed() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let mut render = test_render(render_handle);
        let new_generation = bump_music_map_generation();
        push_all(&mut stream.writer, &[-7_000, 7_000], new_generation, 0);

        assert_eq!(
            render.mix_f32_buffer(music_track_start_frame(), CHANNELS).0,
            0
        );
        assert!(render.active_music.is_some());

        stream.writer.publish_generation_ready(new_generation);
        let (popped, _) = render.mix_f32_buffer(music_track_start_frame(), CHANNELS);
        assert_eq!(popped, CHANNELS);
        assert_eq!(render.mix_f32[0].to_bits(), i16_to_f32(-7_000).to_bits());
        assert_eq!(render.mix_f32[1].to_bits(), i16_to_f32(7_000).to_bits());
    }

    #[test]
    fn stopped_track_does_not_render_an_unpublished_stale_generation() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        activate_music_track();
        let generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        push_all(&mut stream.writer, &[12_000, -12_000], generation, 0);
        let mut render = test_render(render_handle);

        bump_music_map_generation();
        stop_music_track();
        let (total_before, _) = render.begin_callback_nanos(0, false);
        let (popped, _) = render.mix_f32_buffer(total_before, CHANNELS);

        assert_eq!(popped, 0);
        assert_eq!(&render.mix_f32[..CHANNELS], &[0.0, 0.0]);
    }

    #[test]
    fn underrun_zeroes_whole_frames_and_unaligned_tail() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        push_all(&mut stream.writer, &[1234, -1234], generation, 0);
        let mut render = test_render(render_handle);
        let (popped, _) = render.mix_f32_buffer(music_track_start_frame(), 5);

        assert_eq!(popped, 2);
        assert_eq!(render.mix_f32[0].to_bits(), i16_to_f32(1234).to_bits());
        assert_eq!(render.mix_f32[1].to_bits(), i16_to_f32(-1234).to_bits());
        assert_eq!(&render.mix_f32[2..5], &[0.0, 0.0, 0.0]);
    }

    #[test]
    fn underrun_reporting_counts_only_complete_frames() {
        let _guard = GlobalAudioGuard::acquire();
        let (_stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let mut render = test_render(render_handle);
        activate_music_track();
        crate::mark_music_track_started(0);

        for (channels, emitted, popped, underrun) in [
            (0, 5, 0, false),
            (1, 5, 4, true),
            (2, 1, 0, false),
            (2, 5, 4, false),
            (2, 5, 3, true),
            (2, 5, 6, false),
            (6, 17, 12, false),
            (6, 17, 11, true),
        ] {
            render.device_channels = channels;
            assert_eq!(
                render.finish_callback(0, emitted, popped),
                underrun,
                "channels={channels}, emitted={emitted}, popped={popped}"
            );
        }
        stop_music_track();
    }

    #[test]
    fn gain_ramp_still_advances_once_per_device_frame() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let input = [10_000, -10_000, 20_000, -20_000, 30_000, -30_000];
        push_all(&mut stream.writer, &input, generation, 0);
        let mut render = test_render(render_handle);
        set_music_target_gain(0.5);

        let (popped, _) = render.mix_f32_buffer(music_track_start_frame(), input.len());
        assert_eq!(popped, input.len());
        let mut gain = 1.0;
        for (frame, samples) in input.as_chunks::<CHANNELS>().0.iter().enumerate() {
            gain -= MUSIC_GAIN_MAX_STEP;
            for (channel, &sample) in samples.iter().enumerate() {
                let expected = i16_to_f32(sample) * gain;
                assert_eq!(
                    render.mix_f32[frame * CHANNELS + channel].to_bits(),
                    expected.to_bits()
                );
            }
        }
        reset_music_target_gain();
    }

    /// Renders 100 frames at host time 1s with a ramp queued and the start
    /// scheduled `target_offset_frames` from the buffer's first frame.
    fn render_scheduled(
        target_offset_frames: i64,
    ) -> (Vec<i16>, Option<(u64, crate::MusicMapSeg)>) {
        reset_levels();
        crate::position::reset_music_stream_clock_state();
        let generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let input: Vec<i16> = (0..300 * CHANNELS)
            .map(|i| (i / CHANNELS) as i16 + 1)
            .collect();
        push_all(&mut stream.writer, &input, generation, 0);
        let mut render = test_render(render_handle);
        let anchor = 1_000_000_000u64;
        let offset_nanos = target_offset_frames * 1_000_000_000 / i64::from(SAMPLE_RATE);
        crate::position::set_music_start_target(anchor.checked_add_signed(offset_nanos).unwrap());
        activate_music_track();
        let mut output = vec![i16::MAX; 100 * CHANNELS];
        let report = render.render(
            super::OutputBufferMut::I16(&mut output),
            super::CallbackInfo {
                anchor_nanos: anchor,
            },
            std::iter::empty::<QueuedSfx>(),
        );
        assert!(!report.output_underrun);
        (output, stream.played_map.pop())
    }

    #[test]
    fn scheduled_start_beyond_the_buffer_holds_the_music() {
        let _guard = GlobalAudioGuard::acquire();
        let (output, span) = render_scheduled(1000);
        assert!(output.iter().all(|&sample| sample == 0));
        assert!(span.is_none());
        assert!(!crate::position::music_track_has_started());
        assert_eq!(crate::position::music_start_report(), None);
        crate::position::reset_music_stream_clock_state();
    }

    #[test]
    fn scheduled_start_inside_the_buffer_pads_with_silence() {
        let _guard = GlobalAudioGuard::acquire();
        let before = crate::music_total_frames();
        let (output, span) = render_scheduled(48);
        assert!(output[..48 * CHANNELS].iter().all(|&sample| sample == 0));
        assert_eq!(output[48 * CHANNELS], 1);
        let (_, seg) = span.unwrap();
        assert_eq!((seg.stream_frame_start, seg.frames), (0, 52));
        assert_eq!(seg.music_start_sec, 0.0);
        assert!(music_track_start_frame() >= before + 48);
        let report = crate::position::music_start_report().unwrap();
        assert_eq!(report.start_nanos, 1_001_000_000);
        assert_eq!(report.skipped_frames, 0);
        crate::position::reset_music_stream_clock_state();
    }

    #[test]
    fn late_scheduled_start_drops_the_missed_frames() {
        let _guard = GlobalAudioGuard::acquire();
        let (output, span) = render_scheduled(-144);
        assert_eq!(output[0], 145);
        let (_, seg) = span.unwrap();
        assert_eq!(seg.stream_frame_start, 0);
        assert_eq!(seg.music_start_sec, 144.0 * SEC_PER_FRAME);
        let report = crate::position::music_start_report().unwrap();
        assert_eq!(report.start_nanos, 997_000_000);
        assert_eq!(report.skipped_frames, 144);
        crate::position::reset_music_stream_clock_state();
    }

    #[test]
    fn first_played_span_starts_at_zero_after_decode_delay() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        push_all(&mut stream.writer, &[1000, -1000], generation, 0);
        let mut render = test_render(render_handle);
        let delayed_callback = music_track_start_frame() + 123;
        activate_music_track();

        let (popped, _) = render.mix_f32_buffer(delayed_callback, CHANNELS);
        assert_eq!(popped, CHANNELS);
        let (_, seg) = pop_map(&mut stream.played_map);
        assert_eq!(seg.stream_frame_start, 0);
        stop_music_track();
    }

    #[test]
    fn reset_reaches_current_audio_behind_a_full_stale_backlog() {
        let _guard = GlobalAudioGuard::acquire();
        reset_levels();
        let old_generation = music_map_generation();
        let (mut stream, render_handle) = music_transport(SAMPLE_RATE, CHANNELS);
        let block = vec![500; crate::ring::MUSIC_BLOCK_FRAMES * CHANNELS];
        let pool_blocks = stream.writer.capacity_blocks();
        for block_index in 0..pool_blocks - 1 {
            push_all(
                &mut stream.writer,
                &block,
                old_generation,
                block_index * crate::ring::MUSIC_BLOCK_FRAMES,
            );
        }
        let new_generation = bump_music_map_generation();
        push_all(&mut stream.writer, &[700, -700], new_generation, 0);
        stream.writer.publish_generation_ready(new_generation);
        let mut render = test_render(render_handle);

        let (popped, _) = render.mix_f32_buffer(music_track_start_frame(), CHANNELS);
        assert_eq!(popped, CHANNELS);
        assert_eq!(render.mix_f32[0].to_bits(), i16_to_f32(700).to_bits());
        assert_eq!(render.mix_f32[1].to_bits(), i16_to_f32(-700).to_bits());
        assert_eq!(render.stale_blocks_left, pool_blocks - (pool_blocks - 1));
    }
}
