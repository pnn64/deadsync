//! Independent stretching and sample-rate conversion on the music decoder worker.

use super::stretch::{SolaStretcher, SourceSpan};
use super::{
    OUT_FRAMES_PER_CALL, PLANAR_INPUT_CAP_FRAMES, PlanarAccum, RATE_EPS,
    RESAMPLE_MAX_RELATIVE_RATIO, compat_lead_frames, new_resampler, process_resampler,
    trim_resampler_lead, write_resampler_output,
};
use rubato::{Adjustable, Async, ResampleError, Resampler, ResamplerConstructionError};
use std::collections::VecDeque;

/// SOLA spans buffered in the fixed-ratio sample-rate converter. Positions
/// are measured from the first stretched frame, including across packets.
#[derive(Default)]
struct StretchTimeline {
    spans: VecDeque<(u64, SourceSpan)>,
    pushed: u64,
    emitted: u64,
}

impl StretchTimeline {
    fn reset(&mut self) {
        self.spans.clear();
        self.pushed = 0;
        self.emitted = 0;
    }

    // Allow for rounding at the end of a split span (in source frames).
    const FRAME_EPS: f64 = 1e-6;

    fn push(&mut self, span: SourceSpan) {
        if let Some((_, previous)) = self.spans.back_mut()
            && previous.source_per_frame == span.source_per_frame
            && (previous.frame_at(previous.frames as f64) - span.source_frame).abs()
                < Self::FRAME_EPS
        {
            previous.frames += span.frames;
        } else {
            self.spans.push_back((self.pushed, span));
        }
        self.pushed += span.frames as u64;
    }

    /// Map each output sample at its fractional position in the stretched
    /// stream. Switch slopes at the first output sample in the next window.
    fn take(&mut self, frames: usize, input_hz: u32, output_hz: u32, spans: &mut Vec<SourceSpan>) {
        let end = self.emitted + frames as u64;
        let ratio = f64::from(input_hz) / f64::from(output_hz);
        // Rubato advances one step before sampling. Its first sinc is
        // centred half a kernel back, plus one oversampling-table phase.
        // Trimming an integer number of output frames leaves this fractional
        // position in the stretched input at the first retained PCM sample.
        let sinc = super::resampler_params();
        let phase = ((compat_lead_frames(f64::from(output_hz) / f64::from(input_hz)) + 1) as f64)
            .mul_add(ratio, -(sinc.sinc_len as f64 / 2.0))
            + 1.0 / sinc.oversampling_factor as f64;
        while self.emitted < end {
            let next = self.spans.get(1).copied();
            let boundary = next.map(|(start, _)| ((start as f64 - phase) / ratio).ceil() as u64);
            let until = end.min(boundary.unwrap_or(end));
            if until <= self.emitted {
                self.spans.pop_front();
                continue;
            }
            // Keep the final span for the sinc filter's padded tail. An empty
            // source can produce only padding, at ordinary sample spacing.
            let (start, span) = self.spans.front().copied().unwrap_or((
                0,
                SourceSpan {
                    frames: 0,
                    source_frame: 0.0,
                    source_per_frame: 1.0,
                },
            ));
            let stretched_offset =
                |frame: u64, origin: u64| (frame as f64).mul_add(ratio, phase - origin as f64);
            let mut piece = SourceSpan {
                frames: (until - self.emitted) as usize,
                source_frame: span.frame_at(stretched_offset(self.emitted, start)),
                source_per_frame: span.source_per_frame * ratio,
            };
            // When a splice falls between output samples, the interval from
            // the last sample to the next one includes part of both slopes.
            // A discontinuous EOF splice starts at its own source position.
            if boundary == Some(until)
                && let Some((next_start, next_span)) = next
                && (span.frame_at((next_start - start) as f64) - next_span.source_frame).abs()
                    < Self::FRAME_EPS
            {
                let next_frame = next_span.frame_at(stretched_offset(until, next_start));
                if (piece.frame_at(piece.frames as f64) - next_frame).abs() > Self::FRAME_EPS {
                    piece.frames -= 1;
                    if piece.frames > 0 {
                        spans.push(piece);
                    }
                    let last = piece.frame_at(piece.frames as f64);
                    piece = SourceSpan {
                        frames: 1,
                        source_frame: last,
                        source_per_frame: next_frame - last,
                    };
                }
            }
            spans.push(piece);
            self.emitted = until;
        }
    }
}

struct RateConverter {
    resampler: Async<f32>,
    input: PlanarAccum,
    output: Vec<Vec<f32>>,
    ratio: f64,
    lead_frames: usize,
    drained: bool,
}

impl RateConverter {
    fn new(channels: usize, ratio: f64) -> Result<Self, ResamplerConstructionError> {
        let resampler = new_resampler(ratio, RESAMPLE_MAX_RELATIVE_RATIO, channels)?;
        Ok(Self {
            output: vec![vec![0.0; resampler.output_frames_max()]; channels],
            input: PlanarAccum::new(channels, PLANAR_INPUT_CAP_FRAMES),
            resampler,
            ratio,
            lead_frames: compat_lead_frames(ratio),
            drained: false,
        })
    }

    fn reset(&mut self) {
        self.resampler.reset();
        self.resampler
            .set_resample_ratio(self.ratio, false)
            .expect("stored ratio was accepted by this resampler");
        self.input.clear();
        self.lead_frames = compat_lead_frames(self.ratio);
        self.drained = false;
    }
}

/// Decoder-worker-owned stages, retained across loop iterations.
/// Scratch buffers are allocated when a stage becomes active and reused per packet.
/// Matching-rate pitch preservation owns only SOLA and one bounded output chunk;
/// it has no sinc filter, input accumulator, or resampler lead/tail padding.
pub(super) struct MusicStages {
    channels: usize,
    input_hz: u32,
    output_hz: u32,
    stretch: Option<SolaStretcher>,
    converter: Option<RateConverter>,
    stretch_output: Vec<Vec<f32>>,
    timeline: StretchTimeline,
    plain_source_frame: f64,
    finishing: bool,
}

impl MusicStages {
    pub(super) fn new(channels: usize, input_hz: u32, output_hz: u32) -> Self {
        Self {
            channels,
            input_hz,
            output_hz,
            stretch: None,
            converter: None,
            stretch_output: Vec::new(),
            timeline: StretchTimeline::default(),
            plain_source_frame: 0.0,
            finishing: false,
        }
    }

    /// Returns true when buffered source was discarded and timestamps must
    /// be based at the next input packet.
    pub(super) fn set_rate(
        &mut self,
        rate: f32,
        preserve_pitch: bool,
    ) -> Result<bool, ResamplerConstructionError> {
        let changing_speed = (rate - 1.0).abs() > RATE_EPS;
        let needs_stretch = preserve_pitch && changing_speed;
        let needs_conversion =
            self.input_hz != self.output_hz || (!preserve_pitch && changing_speed);
        let stretch_changed = needs_stretch != self.stretch.is_some();
        let mut rebase = stretch_changed || needs_conversion != self.converter.is_some();
        if needs_stretch {
            let stretch = self
                .stretch
                .get_or_insert_with(|| SolaStretcher::new(self.channels, self.input_hz));
            stretch.set_speed_ratio(rate);
        } else {
            self.stretch = None;
        }
        if needs_conversion {
            let ratio = f64::from(self.output_hz)
                / f64::from(self.input_hz)
                / if needs_stretch { 1.0 } else { f64::from(rate) };
            if !stretch_changed
                && let Some(converter) = &mut self.converter
                && converter.resampler.set_resample_ratio(ratio, false).is_ok()
            {
                // Pitch-preserving rate changes leave the converter's ratio and
                // filter history intact. Switching stretch modes rebuilds the
                // sinc filter with the new mode's initial cutoff and input.
                if converter.ratio != ratio {
                    converter.resampler.reset();
                    converter
                        .resampler
                        .set_resample_ratio(ratio, false)
                        .expect("ratio was just accepted by this resampler");
                    converter.lead_frames = compat_lead_frames(ratio);
                    converter.drained = false;
                }
                converter.ratio = ratio;
            } else {
                rebase = true;
                self.converter = Some(RateConverter::new(self.channels, ratio)?);
            }
        } else {
            self.converter = None;
        }
        if needs_stretch && !needs_conversion && self.stretch_output.is_empty() {
            self.stretch_output = (0..self.channels)
                .map(|_| Vec::with_capacity(OUT_FRAMES_PER_CALL))
                .collect();
        }
        if rebase {
            self.plain_source_frame = 0.0;
            self.timeline.reset();
        }
        Ok(rebase)
    }

    pub(super) fn reset(&mut self) {
        if let Some(stretch) = &mut self.stretch {
            stretch.reset();
        }
        if let Some(converter) = &mut self.converter {
            converter.reset();
        }
        self.timeline.reset();
        self.plain_source_frame = 0.0;
        self.finishing = false;
    }

    pub(super) const fn is_direct(&self) -> bool {
        self.stretch.is_none() && self.converter.is_none()
    }

    pub(super) fn push(&mut self, samples: &[i16]) {
        if let Some(stretch) = &mut self.stretch {
            stretch.push_interleaved_i16(samples);
        } else if let Some(converter) = &mut self.converter {
            converter.input.push_i16_interleaved(samples, self.channels);
        }
    }

    pub(super) fn finish(&mut self) {
        self.finishing = true;
        if let Some(stretch) = &mut self.stretch {
            // Every loop iteration resets the stages after draining this tail.
            stretch.finish();
        }
    }

    /// Convert one ready chunk into `output`, returning false when none is
    /// ready. Each span covers the corresponding samples in output order.
    pub(super) fn pull(
        &mut self,
        output: &mut Vec<i16>,
        channels: usize,
        steps: &mut Vec<SourceSpan>,
    ) -> Result<bool, ResampleError> {
        steps.clear();
        let Some(converter) = &mut self.converter else {
            let Some(stretch) = &mut self.stretch else {
                return Ok(false);
            };
            for channel in &mut self.stretch_output {
                channel.clear();
            }
            let Some(span) =
                stretch.pull_window(&mut self.stretch_output, OUT_FRAMES_PER_CALL, channels)
            else {
                return Ok(false);
            };
            write_resampler_output(&self.stretch_output, span.frames, channels, output);
            steps.push(span);
            return Ok(true);
        };
        let need = converter.resampler.input_frames_next();
        if let Some(stretch) = &mut self.stretch {
            let missing = need.saturating_sub(converter.input.available_frames());
            let mut pulled = 0;
            while pulled < missing {
                let Some(span) =
                    stretch.pull_window(&mut converter.input.channels, missing - pulled, channels)
                else {
                    break;
                };
                self.timeline.push(span);
                pulled += span.frames;
            }
        }
        let available = converter.input.available_frames();
        if available < need && (!self.finishing || converter.drained) {
            return Ok(false);
        }
        let consumed = available.min(need);
        let start = converter.input.start_frame;
        if consumed < need {
            converter.drained = consumed == 0;
            for channel in &mut converter.input.channels {
                channel.resize(start + need, 0.0);
            }
        }
        let result = process_resampler(
            &mut converter.resampler,
            &converter.input.channels,
            start,
            &mut converter.output,
        );
        // Padding is temporary: retain only real input, including after errors.
        if consumed < need {
            for channel in &mut converter.input.channels {
                channel.truncate(start + consumed);
            }
        }
        let frames = result?.1;
        converter.input.consume_frames(consumed);
        write_resampler_output(&converter.output, frames, channels, output);
        trim_resampler_lead(output, channels, &mut converter.lead_frames);
        let produced = output.len() / channels.max(1);
        if self.stretch.is_some() {
            self.timeline
                .take(produced, self.input_hz, self.output_hz, steps);
        } else if produced > 0 {
            let source_per_frame = if consumed == 0 || frames == 0 {
                converter.ratio.recip()
            } else {
                consumed as f64 / frames as f64
            };
            steps.push(SourceSpan {
                frames: produced,
                source_frame: self.plain_source_frame,
                source_per_frame,
            });
            self.plain_source_frame =
                (produced as f64).mul_add(source_per_frame, self.plain_source_frame);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, sample_rate: u32, frames: usize) -> Vec<i16> {
        (0..frames)
            .map(|i| {
                (12_000.0 * (i as f32 * hz * std::f32::consts::TAU / sample_rate as f32).sin())
                    as i16
            })
            .collect()
    }

    fn drain(stages: &mut MusicStages, output: &mut Vec<i16>) {
        let mut chunk = Vec::new();
        let mut spans = Vec::new();
        while stages.pull(&mut chunk, 1, &mut spans).unwrap() {
            assert_eq!(spans.iter().map(|s| s.frames).sum::<usize>(), chunk.len());
            output.extend_from_slice(&chunk);
        }
    }

    fn run(stages: &mut MusicStages, input: &[i16], packet_frames: usize) -> Vec<i16> {
        let mut output = Vec::new();
        for packet in input.chunks(packet_frames) {
            stages.push(packet);
            drain(stages, &mut output);
        }
        stages.finish();
        drain(stages, &mut output);
        output
    }

    fn pitch(samples: &[i16], hz: u32) -> f64 {
        let crossings: Vec<_> = samples
            .windows(2)
            .enumerate()
            .filter_map(|(i, pair)| (pair[0] <= 0 && pair[1] > 0).then_some(i))
            .collect();
        (crossings.len() - 1) as f64 * f64::from(hz)
            / (crossings.last().unwrap() - crossings[0]) as f64
    }

    #[test]
    fn stretch_keeps_onset_pitch_and_duration_without_a_converter() {
        let input = sine(440.0, 48_000, 48_000);
        for rate in [0.5, 0.8, 1.2, 2.0] {
            let mut stages = MusicStages::new(1, 48_000, 48_000);
            stages.set_rate(rate, true).unwrap();
            let output = run(&mut stages, &input, 997);
            assert!(stages.converter.is_none());
            // SOLA's first window starts at the source onset without sinc delay.
            assert_eq!(&output[..256], &input[..256]);
            let expected = input.len() as f64 / f64::from(rate);
            // SOLA's initial/final search windows bound duration rounding;
            // the bound grows in output frames when slowing playback.
            let slack = 2.0 * stages.stretch.as_ref().unwrap().window_frames() as f64
                / f64::from(rate.min(1.0));
            assert!(
                (output.len() as f64 - expected).abs() < slack,
                "rate {rate}: got {}, expected {expected}",
                output.len()
            );
            assert!((pitch(&output[4_000..output.len() - 4_000], 48_000) - 440.0).abs() < 4.0);
        }
    }

    #[test]
    fn short_stretched_stream_has_no_filtering_or_padded_tail() {
        // Above the old unity sinc cutoff: bypass intentionally preserves these
        // samples. The short source also needs SOLA's final partial-window drain.
        let input: Vec<i16> = (0..731)
            .map(|i| if i % 2 == 0 { 12_000 } else { -12_000 })
            .collect();
        let mut stages = MusicStages::new(1, 48_000, 48_000);
        stages.set_rate(1.2, true).unwrap();
        let output = run(&mut stages, &input, 137);
        assert_eq!(output, input);
        assert!(!stages.pull(&mut Vec::new(), 1, &mut Vec::new()).unwrap());
    }

    #[test]
    fn real_conversion_and_pitch_changing_rates_still_resample() {
        let input = sine(440.0, 44_100, 44_100);
        for (output_hz, rate, preserve_pitch) in [
            (48_000, 1.2, true),
            (48_000, 0.5, true),
            (48_000, 1.0, true),
            (44_100, 1.2, false),
            (48_000, 1.2, false),
        ] {
            let mut stages = MusicStages::new(1, 44_100, output_hz);
            stages.set_rate(rate, preserve_pitch).unwrap();
            assert!(stages.converter.is_some());
            let output = run(&mut stages, &input, 10_007);
            let expected_len = f64::from(output_hz) / f64::from(rate);
            assert!((output.len() as f64 - expected_len).abs() < 2_880.0);
            let expected_pitch = 440.0 * if preserve_pitch { 1.0 } else { f64::from(rate) };
            assert!(
                (pitch(&output[4_000..output.len() - 4_000], output_hz) - expected_pitch).abs()
                    < 4.0
            );
        }
    }

    #[test]
    fn live_stretch_changes_keep_buffered_audio() {
        let input = sine(440.0, 48_000, 24_000);
        let mut stages = MusicStages::new(1, 48_000, 48_000);
        let mut reference = SolaStretcher::new(1, 48_000);
        let mut actual = Vec::new();
        let mut expected = Vec::new();
        for (packet, rate) in input.chunks(6_000).zip([1.2, 0.8, 1.5, 0.5]) {
            stages.set_rate(rate, true).unwrap();
            reference.set_speed_ratio(rate);
            stages.push(packet);
            reference.push_interleaved_i16(packet);
            let mut spans = Vec::new();
            while stages.pull(&mut actual, 1, &mut spans).unwrap() {
                let mut planar = vec![Vec::new()];
                let frames = reference.pull(&mut planar, actual.len());
                write_resampler_output(&planar, frames, 1, &mut expected);
                assert_eq!(actual, expected);
                assert_eq!(spans.iter().map(|s| s.frames).sum::<usize>(), frames);
            }
        }
    }

    #[test]
    fn mono_output_timestamps_follow_the_audible_channel_through_eof() {
        // Mono output selects the first channel. The silent channel always
        // chooses the earliest splice, while the ramp seeks a matching value.
        let source: Vec<_> = (0..7901i16).flat_map(|frame| [frame, 0]).collect();
        let mut stages = MusicStages::new(2, 48_000, 48_000);
        stages.set_rate(0.8, true).unwrap();
        stages.push(&source);
        stages.finish();
        let mut chunk = Vec::new();
        let mut spans = Vec::new();
        let mut checked = 0;
        while stages.pull(&mut chunk, 1, &mut spans).unwrap() {
            let [span] = spans.as_slice() else {
                panic!("expected one SOLA window")
            };
            for (i, &sample) in chunk.iter().enumerate() {
                assert!((f64::from(sample) - span.frame_at(i as f64)).abs() < 1.0);
                checked += 1;
            }
        }
        assert!(checked > 7901);
    }

    #[test]
    fn resampled_onset_phase_matches_pcm() {
        let source: Vec<_> = (0..1440).map(|i| (i * 32 - 20_000) as i16).collect();
        for hz in [44_100, 96_000, 32_000, 192_000] {
            let mut stages = MusicStages::new(1, 48_000, hz);
            stages.set_rate(1.25, true).unwrap();
            stages.push(&source);
            let (mut chunk, mut spans) = (Vec::new(), Vec::new());
            let mut checked = 0;
            while stages.pull(&mut chunk, 1, &mut spans).unwrap() {
                // These samples are all from the unspliced first window.
                let [span] = spans.as_slice() else { continue };
                for (i, &sample) in chunk.iter().enumerate() {
                    let mapped = (i as f64).mul_add(span.source_per_frame, span.source_frame);
                    if (200.0..1000.0).contains(&mapped) {
                        let observed = (f64::from(sample) * 32768.0 / 32767.0 + 20_000.0) / 32.0;
                        assert!(
                            (observed - mapped).abs() < 0.04,
                            "{hz} Hz: ramp at {observed}, mapped {mapped}"
                        );
                        checked += 1;
                    }
                }
            }
            assert!(checked > 300);
        }
    }

    #[test]
    fn live_splice_times_follow_the_rendered_transients() {
        const HZ: u32 = 48_000;
        // A rising ramp encodes its own source frame in the PCM. Two clicks
        // mark splice boundaries where the crossfade has a single source.
        let mut source: Vec<i16> = (0..12_000).map(|frame| 1000 + frame).collect();
        let clicks = [3_240, 5_400];
        for &frame in &clicks {
            source[frame] += 18_000;
        }
        for output_hz in [HZ, 44_100, 96_000] {
            let mut stages = MusicStages::new(1, HZ, output_hz);
            let mut pcm = Vec::new();
            let mut mapped = Vec::new();
            let mut chunk = Vec::new();
            let mut spans = Vec::new();
            // Change rate with the first SOLA window still being read. The
            // first hop keeps 1.25x, the next uses 1.5x. Buffered samples in
            // both the stretcher and the sinc filter retain their positions.
            stages.set_rate(1.25, true).unwrap();
            for (n, packet) in source.chunks(900).enumerate() {
                if n == 1 {
                    assert!(!stages.set_rate(1.5, true).unwrap());
                }
                stages.push(packet);
                while stages.pull(&mut chunk, 1, &mut spans).unwrap() {
                    pcm.extend_from_slice(&chunk);
                    for span in &spans {
                        mapped.extend((0..span.frames).map(|i| span.frame_at(i as f64)));
                    }
                }
            }
            assert_eq!(pcm.len(), mapped.len());
            for (source_frame, stretched_frame) in clicks.into_iter().zip([2880, 4320]) {
                let center = stretched_frame * output_hz as usize / HZ as usize;
                let peak = (center - 32..=center + 32).max_by_key(|&i| pcm[i]).unwrap();
                assert!(
                    pcm[peak] > source_frame as i16 + 10_000,
                    "missing click at {source_frame} ({output_hz} Hz)"
                );
                assert!(
                    (mapped[peak] - source_frame as f64).abs() < 1.6,
                    "{output_hz} Hz: source click {source_frame}, mapped {}",
                    mapped[peak]
                );
            }
            // Both heads can read the same click at different times, and the
            // sinc filter rings around each copy. Check individual ramp samples
            // well outside their support, including later splice boundaries.
            for (&sample, &frame) in pcm.iter().zip(&mapped).skip(256) {
                if clicks
                    .iter()
                    .all(|&click| (frame - click as f64).abs() > 1000.0)
                {
                    assert!(
                        (f64::from(sample) - 1000.0 - frame).abs() < 2.5,
                        "{output_hz} Hz: PCM {sample} at mapped source frame {frame}"
                    );
                }
            }
        }
    }

    #[test]
    fn stage_switches_and_loop_resets_keep_current_ratio() {
        let input = sine(440.0, 48_000, 24_000);
        let mut stages = MusicStages::new(1, 48_000, 48_000);
        for (rate, preserve_pitch) in [(1.2, true), (1.2, false), (0.8, false), (0.8, true)] {
            stages.set_rate(rate, preserve_pitch).unwrap();
            stages.reset();
            let first = run(&mut stages, &input, 997);
            stages.reset();
            let second = run(&mut stages, &input, 997);
            assert_eq!(first, second);
            let expected_pitch = 440.0 * if preserve_pitch { 1.0 } else { f64::from(rate) };
            assert!(
                (pitch(&first[4_000..first.len() - 4_000], 48_000) - expected_pitch).abs() < 4.0
            );
        }
        stages.set_rate(1.0, true).unwrap();
        assert!(stages.is_direct());
        stages.set_rate(1.0001, false).unwrap();
        assert!(stages.is_direct());
        stages.set_rate(1.2, true).unwrap();
        stages.reset();
        let replay = run(&mut stages, &input, 997);
        assert_eq!(&replay[..256], &input[..256]);
    }
}
