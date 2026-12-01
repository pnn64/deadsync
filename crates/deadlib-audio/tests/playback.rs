use deadlib_audio::stream::{Cut, MusicDecodeContext, OutputFormat, spawn_music_decoder_thread};
use deadlib_audio_core::{
    CallbackClockSource, CallbackInfo, MixControls, MusicMapSeg, OutputBufferMut, RenderState,
    activate_music_track, music_map_generation, music_transport, reset_music_stream_clock_state,
    reset_music_target_gain,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct Wav(PathBuf);

impl Wav {
    fn new(samples: &[i16], hz: u32) -> Self {
        Self::with_channels(samples, hz, 1)
    }

    fn with_channels(samples: &[i16], hz: u32, channels: u16) -> Self {
        assert!(channels > 0);
        assert_eq!(samples.len() % usize::from(channels), 0);
        let path =
            std::env::temp_dir().join(format!("deadsync-playback-{}.wav", std::process::id()));
        let size = (samples.len() * 2) as u32;
        let mut bytes = Vec::with_capacity(44 + size as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + size).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0");
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&hz.to_le_bytes());
        bytes.extend_from_slice(&(hz * u32::from(channels) * 2).to_le_bytes());
        bytes.extend_from_slice(&(channels * 2).to_le_bytes());
        bytes.extend_from_slice(b"\x10\0data");
        bytes.extend_from_slice(&size.to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(&path, bytes).unwrap();
        Self(path)
    }
}

impl Drop for Wav {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}

struct Ogg(PathBuf);

impl Ogg {
    fn new(bytes: &[u8]) -> Self {
        use std::time::{SystemTime, UNIX_EPOCH};

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "deadsync-playback-ogg-{}-{stamp}.ogg",
            std::process::id()
        ));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let fixture = Self(path);
        file.write_all(bytes).unwrap();
        fixture
    }
}

impl Drop for Ogg {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn ogg_page_end(bytes: &[u8], start: usize) -> usize {
    assert_eq!(&bytes[start..start + 4], b"OggS");
    let table_end = start + 27 + usize::from(bytes[start + 26]);
    table_end
        + bytes[start + 27..table_end]
            .iter()
            .map(|&length| usize::from(length))
            .sum::<usize>()
}

fn ogg_page_granule(bytes: &[u8], start: usize) -> u64 {
    u64::from_le_bytes(bytes[start + 6..start + 14].try_into().unwrap())
}

fn decode(wav: &Wav, cut: Cut, rate: f32, hz: u32) -> (Vec<i16>, Vec<MusicMapSeg>) {
    let (mut output, timing) = render_worker(&wav.0, cut, rate, hz);
    let frames: i64 = timing.iter().map(|s| s.frames).sum();
    output.truncate(frames as usize * 2);
    (output, timing)
}

fn render_worker(path: &Path, cut: Cut, rate: f32, hz: u32) -> (Vec<i16>, Vec<MusicMapSeg>) {
    reset_music_stream_clock_state();
    reset_music_target_gain();
    activate_music_track();
    let generation = music_map_generation();
    let (mut stream, render) = music_transport(hz, 2);
    // Fixtures produce less than the decoder's high watermark, so the worker
    // completes before rendering. No wall-clock sleeps or audio device needed.
    let worker = spawn_music_decoder_thread(
        path.to_owned(),
        cut,
        false,
        rate,
        true,
        stream.writer,
        MusicDecodeContext {
            decode_options: Default::default(),
            output: OutputFormat {
                sample_rate_hz: hz,
                channels: 2,
            },
            generation,
        },
    );
    let _writer = worker.thread.join().unwrap();
    let mut renderer = RenderState::new(render, Arc::new(MixControls::new()), 2);
    let mut output = vec![0; hz as usize];
    renderer.render(
        OutputBufferMut::I16(&mut output),
        CallbackInfo {
            anchor_nanos: 1_000_000_000,
            clock: CallbackClockSource::Instant,
        },
        std::iter::empty(),
    );
    let mut timing = Vec::new();
    while let Some((tag, segment)) = stream.played_map.pop() {
        assert_eq!(tag, generation);
        timing.push(segment);
    }
    (output, timing)
}

#[test]
fn stretched_worker_preserves_cuts_fades_channels_and_timing() {
    // One test owns the process-global callback clock and music gain.
    let wav = Wav::new(&vec![12_000; 12_000], 48_000);
    for rate in [0.8, 1.2] {
        for hz in [48_000, 44_100] {
            let cut = Cut {
                length_sec: 0.1,
                fade_out_sec: 0.02,
                ..Cut::default()
            };
            let (output, timing) = decode(&wav, cut, rate, hz);
            assert_eq!(output.len(), (hz / 10 * 2) as usize);
            assert!(output.as_chunks::<2>().0.iter().all(|p| p[0] == p[1]));
            assert!((output[2_000] - 12_000).abs() <= 1);
            assert!(output.last().unwrap().abs() < 30);
            assert_eq!(timing[0].music_start_sec, 0.0);
            for pair in timing.windows(2) {
                let end =
                    pair[0].music_start_sec + pair[0].frames as f64 * pair[0].music_sec_per_frame;
                assert!((end - pair[1].music_start_sec).abs() < 1e-10);
            }
            assert!(
                timing.iter().all(
                    |s| (s.music_sec_per_frame - f64::from(rate) / f64::from(hz)).abs() < 1e-12
                )
            );
        }
        let (output, _) = decode(
            &wav,
            Cut {
                length_sec: 0.1,
                fade_in_sec: 0.02,
                ..Cut::default()
            },
            rate,
            48_000,
        );
        assert_eq!(output[0], 0);
        assert!((output[960] - 6_000).abs() < 10);
        assert_eq!(output[2_560], 12_000);
    }
    drop(wav);

    // A seeked impulse remains at the cut onset at either stretch rate.
    let mut source = vec![0; 8_000];
    source[1_008] = 20_000;
    let wav = Wav::new(&source, 48_000);
    for rate in [0.8, 1.2] {
        let (output, timing) = decode(
            &wav,
            Cut {
                start_sec: 1_008.0 / 48_000.0,
                length_sec: 0.05,
                ..Cut::default()
            },
            rate,
            48_000,
        );
        assert!((output[0] - 20_000).abs() <= 1);
        assert!((timing[0].music_start_sec - 1_008.0 / 48_000.0).abs() < 2.0 / 48_000.0);
    }
    drop(wav);

    // An EOF inside SOLA's first window needs its own drain, with no sinc tail.
    let wav = Wav::new(&vec![12_000; 731], 48_000);
    let (output, timing) = decode(&wav, Cut::default(), 1.2, 48_000);
    assert_eq!(output, vec![12_000; 731 * 2]);
    assert_eq!(timing.iter().map(|s| s.frames).sum::<i64>(), 731);

    let (output, timing) = decode(
        &wav,
        Cut {
            start_sec: -0.03,
            ..Cut::default()
        },
        1.2,
        48_000,
    );
    assert_eq!(&output[..1_200 * 2], &vec![0; 1_200 * 2]);
    assert_eq!(&output[1_200 * 2..], &vec![12_000; 731 * 2]);
    assert_eq!(timing[0].music_start_sec, -0.03);
    drop(wav);

    live_and_looped_playback();
    live_processed_to_direct_reports_source_clock();
    live_changes_after_eof_retire_queued_audio();
    early_decode_error_releases_its_valid_prefix();
    empty_replacement_discards_old_audio();
    damaged_ogg_seek_uses_the_recovered_frame_clock();
    damaged_ogg_playthrough_uses_verified_source_clock();
    damaged_ogg_playthrough_drains_and_resets_processing();
    eos_only_cuts_finish_without_guessing_a_source_clock();
}

fn live_and_looped_playback() {
    use deadlib_audio::stream::{MusicStreamRuntime, StreamCommand};
    use deadlib_audio_core::{
        bump_music_map_generation, music_total_frames, music_track_start_frame,
    };
    use std::time::{Duration, Instant};

    // EOF is inside SOLA's first window; each iteration must retain its tail.
    let wav = Wav::new(&vec![12_000; 731], 48_000);
    reset_music_stream_clock_state();
    let (mut stream, render) = music_transport(48_000, 2);
    let mut runtime = MusicStreamRuntime::new(
        stream.writer,
        OutputFormat {
            sample_rate_hz: 48_000,
            channels: 2,
        },
    );
    let mut generation = music_map_generation();
    runtime.handle(StreamCommand::PlayMusic {
        decode_options: Default::default(),
        path: wav.0.clone(),
        cut: Cut::default(),
        looping: true,
        rate: 1.2,
        preserve_pitch: true,
        generation,
    });
    let mut renderer = RenderState::new(render, Arc::new(MixControls::new()), 2);
    let mut output = [0; 256 * 2];
    for (phase, (rate, preserve_pitch)) in [
        (1.2, true),
        (0.8, true),
        (1.0, true),
        (1.2, false),
        (1.2, true),
    ]
    .into_iter()
    .enumerate()
    {
        if phase > 0 {
            generation = bump_music_map_generation();
            runtime.handle(StreamCommand::SetMusicRate { rate, generation });
            runtime.handle(StreamCommand::SetPreservePitch {
                enabled: preserve_pitch,
                generation,
            });
        }
        let mut captured = Vec::new();
        let mut timing = Vec::new();
        // The clock is only a deadlock watchdog; callbacks use injected time.
        let deadline = Instant::now() + Duration::from_secs(5);
        while captured.len() < 731 * 2 * 4 {
            assert!(
                Instant::now() < deadline,
                "decoder stalled in phase {phase}"
            );
            let start = music_total_frames();
            renderer.render(
                OutputBufferMut::I16(&mut output),
                CallbackInfo {
                    anchor_nanos: 1_000_000_000 + start * 1_000_000_000 / 48_000,
                    clock: CallbackClockSource::Instant,
                },
                std::iter::empty(),
            );
            while let Some((tag, segment)) = stream.played_map.pop() {
                if tag != generation {
                    assert!(
                        timing.is_empty(),
                        "old generation resumed after the transition"
                    );
                    continue;
                }
                let callback_frame = start.saturating_sub(music_track_start_frame());
                let first = (segment.stream_frame_start as u64 - callback_frame) as usize * 2;
                let end = first + segment.frames as usize * 2;
                captured.extend_from_slice(&output[first..end]);
                timing.push(segment);
            }
            std::thread::yield_now();
        }
        if preserve_pitch || rate == 1.0 {
            assert!(captured.iter().all(|&sample| sample == 12_000));
            assert!(
                timing
                    .iter()
                    .all(|s| (s.music_sec_per_frame - f64::from(rate) / 48_000.0).abs() < 1e-12)
            );
            let starts: Vec<_> = timing
                .iter()
                .filter(|s| s.music_start_sec == 0.0)
                .map(|s| s.stream_frame_start)
                .collect();
            assert!(starts.len() >= 2);
            // Callback gaps can occur in this deliberately unpaced harness;
            // count only frames the decoder actually emitted between loop starts.
            let mut iteration_frames = None;
            for segment in &timing {
                if segment.music_start_sec == 0.0 {
                    if let Some(frames) = iteration_frames {
                        assert_eq!(frames, 731);
                    }
                    iteration_frames = Some(0);
                }
                if let Some(frames) = &mut iteration_frames {
                    *frames += segment.frames;
                }
            }
        } else {
            assert!(captured.iter().any(|&sample| sample > 11_000));
            assert!(
                timing
                    .iter()
                    .any(|s| s.music_sec_per_frame > 1.1 / 48_000.0)
            );
        }
    }
    // The caller invalidates queued audio before the asynchronous stop handoff.
    reset_music_stream_clock_state();
    bump_music_map_generation();
    runtime.handle(StreamCommand::StopMusic);
    assert!(!deadlib_audio_core::music_track_active());
    output.fill(123);
    renderer.render(
        OutputBufferMut::I16(&mut output),
        CallbackInfo {
            anchor_nanos: 2_000_000_000,
            clock: CallbackClockSource::Instant,
        },
        std::iter::empty(),
    );
    assert!(output.iter().all(|&sample| sample == 0));
    drop(runtime);
}

fn live_processed_to_direct_reports_source_clock() {
    use deadlib_audio::stream::{MusicStreamRuntime, StreamCommand};
    use deadlib_audio_core::{
        PlayedMapReader, bump_music_map_generation, music_total_frames, music_track_start_frame,
    };
    use deadlib_audio_decode::{DecodeOptions, open_file};
    use std::time::{Duration, Instant};

    const HZ: u32 = 44_100;
    const DIRECT_FRAMES: usize = 1_024;

    fn callback(renderer: &mut RenderState, output: &mut [i16]) {
        output.fill(123);
        renderer.render(
            OutputBufferMut::I16(output),
            CallbackInfo {
                anchor_nanos: 6_000_000_000 + music_total_frames() * 1_000_000_000 / u64::from(HZ),
                clock: CallbackClockSource::Instant,
            },
            std::iter::empty(),
        );
    }

    fn wait_for_paused_generation(
        renderer: &mut RenderState,
        maps: &mut PlayedMapReader,
        previous: u64,
        generation: u64,
    ) -> f64 {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut output = [0; 16 * 2];
        loop {
            callback(renderer, &mut output);
            assert_eq!(output, [0; 16 * 2]);
            let mut observed = None;
            while let Some((tag, segment)) = maps.pop() {
                assert!(tag == previous || tag == generation);
                assert_eq!(segment.frames, 16);
                assert_eq!(segment.music_sec_per_frame, 0.0);
                if tag == generation {
                    observed = Some(segment.music_start_sec);
                } else {
                    assert!(observed.is_none(), "old generation resumed after readiness");
                }
            }
            if let Some(start) = observed {
                return start;
            }
            assert!(
                Instant::now() < deadline,
                "live decoder never published generation {generation}"
            );
            std::thread::yield_now();
        }
    }

    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/music/credits.ogg");
    let mut clean = open_file(&source, DecodeOptions::default()).unwrap();
    assert_eq!(clean.sample_rate_hz, HZ);
    assert_eq!(clean.channels, 2);
    reset_music_stream_clock_state();
    reset_music_target_gain();
    let (mut stream, render) = music_transport(HZ, 2);
    let controls = Arc::new(MixControls::new());
    controls.set_stream_paused(true);
    let mut renderer = RenderState::new(render, Arc::clone(&controls), 2);
    let mut runtime = MusicStreamRuntime::new(
        stream.writer,
        OutputFormat {
            sample_rate_hz: HZ,
            channels: 2,
        },
    );
    let old_generation = bump_music_map_generation();
    runtime.handle(StreamCommand::PlayMusic {
        decode_options: Default::default(),
        path: source,
        cut: Cut {
            start_sec: 2.0,
            ..Cut::default()
        },
        looping: false,
        rate: 1.2,
        preserve_pitch: true,
        generation: old_generation,
    });
    wait_for_paused_generation(
        &mut renderer,
        &mut stream.played_map,
        old_generation,
        old_generation,
    );

    // Keep an active processed block and queued audio at the transition. The
    // infinite cut and paused transport prevent the long source from reaching
    // EOF; readiness, rather than elapsed wall time, gates each callback.
    controls.set_stream_paused(false);
    let mut old_output = [0; 64 * 2];
    callback(&mut renderer, &mut old_output);
    assert!(old_output.iter().any(|&sample| sample != 0));
    let mut old_frames = 0;
    while let Some((tag, segment)) = stream.played_map.pop() {
        assert_eq!(tag, old_generation);
        assert!((segment.music_sec_per_frame - f64::from(1.2_f32) / f64::from(HZ)).abs() < 1e-12);
        old_frames += segment.frames;
    }
    assert_eq!(old_frames, 64);
    controls.set_stream_paused(true);
    let generation = bump_music_map_generation();
    runtime.handle(StreamCommand::SetMusicRate {
        rate: 1.0,
        generation,
    });
    let reported_start = wait_for_paused_generation(
        &mut renderer,
        &mut stream.played_map,
        old_generation,
        generation,
    );
    let reported_frame = reported_start * f64::from(HZ);
    assert!(reported_frame.is_finite() && reported_frame >= 0.0);
    assert!(
        (reported_frame - reported_frame.round()).abs() < 1e-6,
        "direct audio inherited a fractional processed source clock"
    );
    let first = reported_frame.round() as usize;

    // Decode the independent intact source from zero, without reusing the
    // worker's seek or processing state. Varying PCM makes a clock-only shift
    // observable. Public controls do not force a particular held-chunk race.
    let mut pcm = Vec::new();
    let mut packet = Vec::new();
    while pcm.len() < (first + DIRECT_FRAMES) * 2 {
        assert!(clean.reader.read_dec_packet_into(&mut packet).unwrap());
        pcm.extend_from_slice(&packet);
    }
    let expected = &pcm[first * 2..(first + DIRECT_FRAMES) * 2];
    assert!(
        expected
            .chunks_exact(2)
            .zip(expected[2..].chunks_exact(2))
            .any(|(left, right)| left != right)
    );

    controls.set_stream_paused(false);
    let callback_frame = music_total_frames().saturating_sub(music_track_start_frame());
    let mut output = [0; DIRECT_FRAMES * 2];
    callback(&mut renderer, &mut output);
    if let Some(sample) = output.iter().zip(expected).position(|(a, b)| a != b) {
        panic!(
            "live direct PCM disagrees with reported source frame {first}, sample {sample}: {} != {}",
            output[sample], expected[sample]
        );
    }
    let mut rendered = 0;
    while let Some((tag, segment)) = stream.played_map.pop() {
        assert_eq!(tag, generation);
        assert_eq!(
            segment.stream_frame_start,
            callback_frame as i64 + rendered as i64
        );
        assert!(segment.frames > 0);
        assert_eq!(segment.music_sec_per_frame, 1.0 / f64::from(HZ));
        assert!(
            (segment.music_start_sec * f64::from(HZ) - (first + rendered) as f64).abs() < 1e-6,
            "direct PCM source clock changed within the ready generation"
        );
        rendered += segment.frames as usize;
    }
    assert_eq!(rendered, DIRECT_FRAMES);
    runtime.handle(StreamCommand::StopMusic);
}

fn live_changes_after_eof_retire_queued_audio() {
    use deadlib_audio::stream::{MusicStreamRuntime, StreamCommand};
    use deadlib_audio_core::{PlayedMapReader, bump_music_map_generation, music_total_frames};
    use std::time::{Duration, Instant};

    const HZ: u32 = 48_000;
    const CALLBACK_FRAMES: usize = 16;

    fn callback(renderer: &mut RenderState, output: &mut [i16]) {
        output.fill(123);
        renderer.render(
            OutputBufferMut::I16(output),
            CallbackInfo {
                anchor_nanos: 5_000_000_000 + music_total_frames() * 1_000_000_000 / u64::from(HZ),
                clock: CallbackClockSource::Instant,
            },
            std::iter::empty(),
        );
    }

    fn wait_for_paused_generation(
        renderer: &mut RenderState,
        maps: &mut PlayedMapReader,
        generation: u64,
    ) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut output = [0; CALLBACK_FRAMES * 2];
        loop {
            callback(renderer, &mut output);
            assert_eq!(output, [0; CALLBACK_FRAMES * 2]);
            let mut observed = false;
            while let Some((tag, segment)) = maps.pop() {
                assert_eq!(tag, generation);
                assert_eq!(segment.frames, CALLBACK_FRAMES as i64);
                assert_eq!(segment.music_sec_per_frame, 0.0);
                observed = true;
            }
            if observed {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "short decoder never became ready"
            );
            std::thread::yield_now();
        }
    }

    for mode in ["rate", "pitch", "rapid"] {
        // Less than the 100 ms prefill, with three output blocks. Readiness can
        // only be published by completion, while paused callbacks preserve the
        // whole queue. A later cut has distinct PCM and an independent origin.
        let mut source = vec![12_000; 731];
        source[512..].fill(-7_000);
        let wav = Wav::new(&source, HZ);
        reset_music_stream_clock_state();
        reset_music_target_gain();
        let (mut stream, render) = music_transport(HZ, 2);
        let controls = Arc::new(MixControls::new());
        controls.set_stream_paused(true);
        let mut renderer = RenderState::new(render, Arc::clone(&controls), 2);
        let mut runtime = MusicStreamRuntime::new(
            stream.writer,
            OutputFormat {
                sample_rate_hz: HZ,
                channels: 2,
            },
        );
        let old_generation = bump_music_map_generation();
        let initial_rate = if mode == "rate" { 1.0 } else { 1.2 };
        runtime.handle(StreamCommand::PlayMusic {
            decode_options: Default::default(),
            path: wav.0.clone(),
            cut: Cut::default(),
            looping: false,
            rate: initial_rate,
            preserve_pitch: true,
            generation: old_generation,
        });
        wait_for_paused_generation(&mut renderer, &mut stream.played_map, old_generation);

        controls.set_stream_paused(false);
        let mut output = [0; CALLBACK_FRAMES * 2];
        callback(&mut renderer, &mut output);
        assert_eq!(output, [12_000; CALLBACK_FRAMES * 2], "{mode}");
        let (tag, segment) = stream.played_map.pop().unwrap();
        assert_eq!(
            (tag, segment.frames),
            (old_generation, CALLBACK_FRAMES as i64)
        );
        assert_eq!(segment.music_start_sec, 0.0);
        assert!(
            (segment.music_sec_per_frame - f64::from(initial_rate) / f64::from(HZ)).abs() < 1e-12
        );
        assert!(stream.played_map.pop().is_none());

        // Commands arrive after terminal readiness, with the old first block
        // still active and two blocks queued. Pause again so a stalled handoff
        // cannot appear to succeed simply by consuming all stale samples.
        controls.set_stream_paused(true);
        let generation = bump_music_map_generation();
        match mode {
            "rate" => runtime.handle(StreamCommand::SetMusicRate {
                rate: 1.2,
                generation,
            }),
            "pitch" => runtime.handle(StreamCommand::SetPreservePitch {
                enabled: false,
                generation,
            }),
            "rapid" => {
                runtime.handle(StreamCommand::SetMusicRate {
                    rate: 0.8,
                    generation,
                });
                let generation = bump_music_map_generation();
                runtime.handle(StreamCommand::SetPreservePitch {
                    enabled: false,
                    generation,
                });
                let generation = bump_music_map_generation();
                runtime.handle(StreamCommand::SetMusicRate {
                    rate: 1.0,
                    generation,
                });
                for _ in 0..2 {
                    runtime.handle(StreamCommand::SetPreservePitch {
                        enabled: true,
                        generation,
                    });
                }
            }
            _ => unreachable!(),
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            callback(&mut renderer, &mut output);
            assert_eq!(output, [0; CALLBACK_FRAMES * 2]);
            let mut stale = false;
            while let Some((tag, segment)) = stream.played_map.pop() {
                assert_eq!(
                    tag, old_generation,
                    "completed worker invented replacement PCM: {mode}"
                );
                assert_eq!(segment.music_sec_per_frame, 0.0);
                stale = true;
            }
            if !stale {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{mode} change after EOF retained old audio and timing"
            );
            std::thread::yield_now();
        }
        controls.set_stream_paused(false);
        for _ in 0..2 {
            callback(&mut renderer, &mut output);
            assert_eq!(
                output,
                [0; CALLBACK_FRAMES * 2],
                "{mode} replayed old music"
            );
            assert!(
                stream.played_map.pop().is_none(),
                "{mode} retained stale timing"
            );
        }

        // Reusing the same runtime must still produce a new generation, with
        // its own samples and source origin, after the empty live handoff.
        controls.set_stream_paused(true);
        let next_generation = bump_music_map_generation();
        runtime.handle(StreamCommand::PlayMusic {
            decode_options: Default::default(),
            path: wav.0.clone(),
            cut: Cut {
                start_sec: 512.25 / f64::from(HZ),
                length_sec: 32.0 / f64::from(HZ),
                ..Cut::default()
            },
            looping: false,
            rate: 1.0,
            preserve_pitch: false,
            generation: next_generation,
        });
        wait_for_paused_generation(&mut renderer, &mut stream.played_map, next_generation);
        controls.set_stream_paused(false);
        for start in [512, 528] {
            callback(&mut renderer, &mut output);
            assert_eq!(output, [-7_000; CALLBACK_FRAMES * 2], "{mode}");
            let (tag, segment) = stream.played_map.pop().unwrap();
            assert_eq!(
                (tag, segment.frames),
                (next_generation, CALLBACK_FRAMES as i64)
            );
            assert!((segment.music_start_sec - f64::from(start) / f64::from(HZ)).abs() < 1e-12);
            assert_eq!(segment.music_sec_per_frame, 1.0 / f64::from(HZ));
            assert!(stream.played_map.pop().is_none());
        }
        callback(&mut renderer, &mut output);
        assert_eq!(output, [0; CALLBACK_FRAMES * 2]);
        assert!(stream.played_map.pop().is_none());
        runtime.handle(StreamCommand::StopMusic);
    }
}

fn early_decode_error_releases_its_valid_prefix() {
    use deadlib_audio_core::bump_music_map_generation;

    const HZ: u32 = 48_000;
    const PREFIX_FRAMES: usize = 4_096;
    // The first packet is valid; the second is advertised but missing. This
    // reaches a decoder error after publishing less than the 100 ms prefill.
    let wav = Wav::new(&vec![12_000; PREFIX_FRAMES * 2], HZ);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&wav.0)
        .unwrap()
        .set_len((44 + PREFIX_FRAMES * 2) as u64)
        .unwrap();

    reset_music_stream_clock_state();
    reset_music_target_gain();
    let (mut stream, render) = music_transport(HZ, 2);
    // Keep the renderer on the old generation, as an already-open device would
    // be. Constructing it after the worker joins would hide missing readiness.
    let mut renderer = RenderState::new(render, Arc::new(MixControls::new()), 2);
    let generation = bump_music_map_generation();
    activate_music_track();
    let worker = spawn_music_decoder_thread(
        wav.0.clone(),
        Cut::default(),
        false,
        1.0,
        false,
        stream.writer,
        MusicDecodeContext {
            decode_options: Default::default(),
            output: OutputFormat {
                sample_rate_hz: HZ,
                channels: 2,
            },
            generation,
        },
    );
    // Only 4096 frames can be produced, below the high watermark; there is no
    // consumer-dependent wait. The unit companion also checks the error Result.
    let _writer = worker.thread.join().expect("decoder worker panicked");
    let mut output = vec![123; (PREFIX_FRAMES + 256) * 2];
    renderer.render(
        OutputBufferMut::I16(&mut output),
        CallbackInfo {
            anchor_nanos: 3_000_000_000,
            clock: CallbackClockSource::Instant,
        },
        std::iter::empty(),
    );

    assert_eq!(
        &output[..PREFIX_FRAMES * 2],
        &vec![12_000; PREFIX_FRAMES * 2]
    );
    assert!(
        output[PREFIX_FRAMES * 2..]
            .iter()
            .all(|&sample| sample == 0)
    );
    let mut frames = 0_i64;
    while let Some((tag, segment)) = stream.played_map.pop() {
        assert_eq!(tag, generation);
        assert!((segment.music_start_sec - frames as f64 / f64::from(HZ)).abs() < 1e-12);
        assert_eq!(segment.music_sec_per_frame, 1.0 / f64::from(HZ));
        frames += segment.frames;
    }
    assert_eq!(frames, PREFIX_FRAMES as i64);
    deadlib_audio_core::stop_music_track();
}

fn assert_empty_replacement(path: &Path, cut: Cut, hz: u32, looping: bool) {
    use deadlib_audio_core::{MusicBlockTiming, bump_music_map_generation};

    reset_music_stream_clock_state();
    reset_music_target_gain();
    activate_music_track();
    let old_generation = music_map_generation();
    let (mut stream, render) = music_transport(hz, 2);
    let old = [12_000; deadlib_audio_core::ring::MUSIC_BLOCK_FRAMES * 2];
    for frame in [0, deadlib_audio_core::ring::MUSIC_BLOCK_FRAMES] {
        assert_eq!(
            stream.writer.try_push(
                &old,
                MusicBlockTiming {
                    generation: old_generation,
                    music_start_sec: frame as f64 / f64::from(hz),
                    music_sec_per_frame: 1.0 / f64::from(hz),
                },
            ),
            old.len()
        );
    }
    stream.writer.publish_generation_ready(old_generation);
    let mut renderer = RenderState::new(render, Arc::new(MixControls::new()), 2);
    let mut output = [0; 16 * 2];
    renderer.render(
        OutputBufferMut::I16(&mut output),
        CallbackInfo {
            anchor_nanos: 4_000_000_000,
            clock: CallbackClockSource::Instant,
        },
        std::iter::empty(),
    );
    assert_eq!(output, [12_000; 16 * 2]);
    let (tag, segment) = stream.played_map.pop().unwrap();
    assert_eq!((tag, segment.frames), (old_generation, 16));
    assert!(stream.played_map.pop().is_none());

    // Match a replacement requested between device callbacks. The renderer has
    // both active and queued old audio and never observes the brief stop/reset.
    reset_music_stream_clock_state();
    let generation = bump_music_map_generation();
    activate_music_track();
    let worker = spawn_music_decoder_thread(
        path.to_owned(),
        cut,
        looping,
        1.0,
        false,
        stream.writer,
        MusicDecodeContext {
            decode_options: Default::default(),
            output: OutputFormat {
                sample_rate_hz: hz,
                channels: 2,
            },
            generation,
        },
    );
    // The looping empty-WAV case must finish without waiting for a consumer or
    // reopening indefinitely. EOS policy cases use a finite nonlooping cut, so
    // accidentally emitted audio fails assertions instead of filling the queue.
    let mut writer = worker
        .thread
        .join()
        .expect("empty replacement worker panicked");
    for callback in 1..=2 {
        output.fill(123);
        renderer.render(
            OutputBufferMut::I16(&mut output),
            CallbackInfo {
                anchor_nanos: 4_000_000_000 + callback * 1_000_000,
                clock: CallbackClockSource::Instant,
            },
            std::iter::empty(),
        );
        assert_eq!(output, [0; 16 * 2], "empty replacement replayed old music");
        assert!(
            stream.played_map.pop().is_none(),
            "empty replacement published timing"
        );
    }
    assert_eq!(
        writer.outstanding_blocks(),
        0,
        "stale audio was not recycled"
    );

    // Completing an empty generation must leave the same transport usable by
    // the next ordinary generation, with its own samples and source clock.
    let next_generation = bump_music_map_generation();
    let next = [-7_000; 16 * 2];
    assert_eq!(
        writer.try_push(
            &next,
            MusicBlockTiming {
                generation: next_generation,
                music_start_sec: 3.0,
                music_sec_per_frame: 1.0 / f64::from(hz),
            },
        ),
        next.len()
    );
    writer.publish_generation_ready(next_generation);
    renderer.render(
        OutputBufferMut::I16(&mut output),
        CallbackInfo {
            anchor_nanos: 4_003_000_000,
            clock: CallbackClockSource::Instant,
        },
        std::iter::empty(),
    );
    assert_eq!(output, next);
    let (tag, segment) = stream.played_map.pop().unwrap();
    assert_eq!((tag, segment.frames), (next_generation, 16));
    assert_eq!(segment.music_start_sec, 3.0);
    assert!(stream.played_map.pop().is_none());
    deadlib_audio_core::stop_music_track();
}

fn empty_replacement_discards_old_audio() {
    for input_hz in [48_000, 44_100] {
        let wav = Wav::new(&[12_000; 32], input_hz);
        assert_empty_replacement(
            &wav.0,
            Cut {
                start_sec: 2.0,
                length_sec: 0.02,
                ..Cut::default()
            },
            48_000,
            // A broken converter can manufacture a padded tail. Keep that
            // case finite so it fails the no-map check instead of looping.
            input_hz == 48_000,
        );
    }
}

fn damaged_ogg_seek_uses_the_recovered_frame_clock() {
    use deadlib_audio::stream::snap_music_start_sec;
    use deadlib_audio_decode::{DecodeOptions, open_file, snap_start_forward_to_packet};

    const CUT_FRAMES: usize = 2_048;
    // Pinned libvorbis reports first block size 256 with no emitted PCM for both
    // sources. Its intact packet endpoints also establish the expected clamps.
    const PRIMING_FRAMES: u64 = 128;
    for (asset, lost_page, expected_first, accepts_snap) in [
        ("music/credits.ogg", 64, 304_832, true),
        ("music/SRPG10-GameOver.ogg", 17, 772_672, false),
    ] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets")
            .join(asset);
        let bytes = std::fs::read(&source).unwrap();
        let mut lost_start = 0;
        let mut lower = 0;
        for _ in 0..lost_page {
            lower = ogg_page_granule(&bytes, lost_start);
            lost_start = ogg_page_end(&bytes, lost_start);
        }
        let lost_end = ogg_page_end(&bytes, lost_start);
        let lost_granule = ogg_page_granule(&bytes, lost_start);
        let upper = ogg_page_granule(&bytes, lost_end);
        assert_eq!(
            bytes[lost_end + 5] & 1,
            0,
            "survivor starts a complete packet"
        );

        // Decode the intact source to identify its first packet endpoint after the
        // lost page. That surviving packet becomes pre-roll, so its endpoint is
        // the first frame whose overlap can be decoded independently after the hole.
        let mut clean = open_file(&source, DecodeOptions::default()).unwrap();
        assert_eq!(clean.channels, 2);
        let hz = clean.sample_rate_hz;
        let mut pcm = Vec::new();
        let mut packet = Vec::new();
        let mut first_decodable = None;
        loop {
            assert!(clean.reader.read_dec_packet_into(&mut packet).unwrap());
            assert!(!packet.is_empty());
            pcm.extend_from_slice(&packet);
            let end = (pcm.len() / clean.channels) as u64;
            if first_decodable.is_none() && end > lost_granule {
                first_decodable = Some(end);
            }
            if first_decodable
                .is_some_and(|start| end >= start + PRIMING_FRAMES + CUT_FRAMES as u64 + 1)
            {
                break;
            }
        }
        let first_decodable = first_decodable.unwrap();
        assert_eq!(
            first_decodable, expected_first,
            "intact oracle endpoint: {asset}"
        );
        assert!(first_decodable + PRIMING_FRAMES + (CUT_FRAMES as u64) < upper);

        let mut changed = bytes[..lost_start].to_vec();
        changed.extend_from_slice(&bytes[lost_end..]);
        let fixture = Ogg::new(&changed);

        let target = lower + (lost_granule - lower) / 2;
        assert!(target > u64::from(hz)); // Exercise the worker's actual Ogg seek.
        assert!(target - deadlib_audio_core::ring::PREROLL_IN_FRAMES > lower);
        let requested_sec = target as f64 / f64::from(hz);
        let boundary_sec = (first_decodable + PRIMING_FRAMES) as f64 / f64::from(hz);
        assert_eq!(
            snap_start_forward_to_packet(&fixture.0, requested_sec).unwrap(),
            Some(boundary_sec),
            "verified preview boundary: {asset}"
        );
        assert_eq!(boundary_sec - requested_sec <= 0.25, accepts_snap);
        let snapped = snap_music_start_sec(&fixture.0, requested_sec);
        assert_eq!(
            snapped,
            if accepts_snap {
                boundary_sec
            } else {
                requested_sec
            },
            "practice keeps the requested start when the snap exceeds 250 ms: {asset}"
        );

        for (mode, start_sec) in [
            ("direct", requested_sec),
            ("practice preview", f64::from(snapped as f32)),
        ] {
            // Practice narrows the returned time to f32; the worker then floors source
            // frames. Preserve that existing quantization instead of using the rounded
            // metadata frame. A rejected long snap can still clamp during actual seek.
            let requested_frame = (start_sec * f64::from(hz)).floor() as u64;
            let audible_frame = requested_frame.max(first_decodable);
            let begin = audible_frame as usize * clean.channels;
            let expected = &pcm[begin..begin + CUT_FRAMES * clean.channels];
            assert!(expected.iter().any(|&sample| sample != 0));
            let (output, timing) = render_worker(
                &fixture.0,
                Cut {
                    start_sec,
                    length_sec: CUT_FRAMES as f64 / f64::from(hz),
                    ..Cut::default()
                },
                1.0,
                hz,
            );

            // A forward clamp starts recovered PCM immediately and preserves the
            // requested output duration; only the source-clock origin moves forward.
            assert_eq!(&output[..expected.len()], expected, "{asset}/{mode}");
            assert!(output[expected.len()..].iter().all(|&sample| sample == 0));
            let mut frames = 0_i64;
            assert!(!timing.is_empty());
            for segment in timing {
                assert_eq!(segment.stream_frame_start, frames);
                let expected_start = (audible_frame as f64 + frames as f64) / f64::from(hz);
                assert!(
                    (segment.music_start_sec - expected_start).abs() < 1e-12,
                    "{asset}/{mode}"
                );
                assert_eq!(segment.music_sec_per_frame, 1.0 / f64::from(hz));
                frames += segment.frames;
            }
            assert_eq!(frames, CUT_FRAMES as i64);
            deadlib_audio_core::stop_music_track();
        }
    }
}

fn damaged_ogg_playthrough_uses_verified_source_clock() {
    use deadlib_audio_decode::{DecodeOptions, open_file};

    const OUTPUT_FRAMES: usize = 2_048;
    for (asset, lost_page, expected_first, continued) in [
        ("music/credits.ogg", 64, 304_832, false),
        ("media/stepmania-395/training.ogg", 8, 93_824, true),
    ] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets")
            .join(asset);
        let bytes = std::fs::read(&source).unwrap();
        let mut lost_start = 0;
        let mut lower = 0;
        for _ in 0..lost_page {
            lower = ogg_page_granule(&bytes, lost_start);
            lost_start = ogg_page_end(&bytes, lost_start);
        }
        let lost_end = ogg_page_end(&bytes, lost_start);
        let lost_granule = ogg_page_granule(&bytes, lost_start);
        let upper = ogg_page_granule(&bytes, lost_end);
        assert_eq!(bytes[lost_end + 5] & 1 != 0, continued);
        assert_eq!(bytes[lost_end + 5] & 4, 0, "survivor has a non-EOS anchor");

        // The intact decoder identifies complete packet endpoints. The pinned
        // libvorbis goldens below independently fix the first clean overlap;
        // Training first loses a packet continued from the unavailable page.
        let mut clean = open_file(&source, DecodeOptions::default()).unwrap();
        assert_eq!(clean.channels, 2);
        let hz = clean.sample_rate_hz;
        let mut pcm = Vec::new();
        let mut packet = Vec::new();
        let mut after_loss = 0;
        let mut first = None;
        loop {
            assert!(clean.reader.read_dec_packet_into(&mut packet).unwrap());
            assert!(!packet.is_empty());
            pcm.extend_from_slice(&packet);
            let end = (pcm.len() / clean.channels) as u64;
            if first.is_none() && end > lost_granule {
                after_loss += 1;
                if after_loss == 1 + usize::from(continued) {
                    first = Some(end);
                }
            }
            if first.is_some_and(|first| end >= first + OUTPUT_FRAMES as u64) {
                break;
            }
        }
        let first = first.unwrap();
        assert_eq!(first, expected_first, "intact oracle endpoint: {asset}");
        assert!(first + (OUTPUT_FRAMES as u64) < upper);
        assert!(lower > u64::from(hz) + 257); // Exercise the actual worker seek.

        for corrupt_checksum in [false, true] {
            let mut changed = bytes.clone();
            if corrupt_checksum {
                changed[lost_start + 22] ^= 1;
            } else {
                drop(changed.drain(lost_start..lost_end));
            }
            let fixture = Ogg::new(&changed);
            for prefix_frames in [257, 1] {
                let start = lower - prefix_frames as u64;
                let start_sec = (start as f64 + 0.25) / f64::from(hz);
                assert_eq!((start_sec * f64::from(hz)).floor() as u64, start);
                let prefix = &pcm[start as usize * 2..lower as usize * 2];
                let suffix =
                    &pcm[first as usize * 2..(first as usize + OUTPUT_FRAMES - prefix_frames) * 2];
                if prefix_frames > 1 {
                    assert!(prefix.iter().any(|&sample| sample != 0));
                }
                assert!(suffix.iter().any(|&sample| sample != 0));
                let mut expected = prefix.to_vec();
                expected.extend_from_slice(suffix);

                let (output, timing) = render_worker(
                    &fixture.0,
                    Cut {
                        start_sec,
                        length_sec: OUTPUT_FRAMES as f64 / f64::from(hz),
                        ..Cut::default()
                    },
                    1.0,
                    hz,
                );
                if let Some(sample) = output[..expected.len()]
                    .iter()
                    .zip(&expected)
                    .position(|(actual, expected)| actual != expected)
                {
                    panic!(
                        "play-through PCM mismatch for {asset}, checksum={corrupt_checksum}, prefix={prefix_frames}, sample={sample}: {} != {}",
                        output[sample], expected[sample]
                    );
                }
                assert!(output[expected.len()..].iter().all(|&sample| sample == 0));

                // Output time remains contiguous, while source time skips the
                // unavailable span. No timing segment may bridge the hole.
                let mut rendered = 0;
                let mut saw_jump = false;
                for segment in timing {
                    assert_eq!(segment.stream_frame_start, rendered as i64);
                    assert!(segment.frames > 0);
                    let frames = segment.frames as usize;
                    let source_frame = if rendered < prefix_frames {
                        assert!(
                            rendered + frames <= prefix_frames,
                            "map crossed unverified audio"
                        );
                        start + rendered as u64
                    } else {
                        saw_jump |= rendered == prefix_frames;
                        first + (rendered - prefix_frames) as u64
                    };
                    assert!(
                        (segment.music_start_sec - source_frame as f64 / f64::from(hz)).abs()
                            < 1e-12,
                        "play-through source clock for {asset}, checksum={corrupt_checksum}, prefix={prefix_frames}, output={rendered}"
                    );
                    assert_eq!(segment.music_sec_per_frame, 1.0 / f64::from(hz));
                    rendered += frames;
                }
                assert!(saw_jump, "missing source-clock discontinuity: {asset}");
                assert_eq!(rendered, OUTPUT_FRAMES);
                deadlib_audio_core::stop_music_track();
            }
        }
    }
}

fn damaged_ogg_playthrough_drains_and_resets_processing() {
    use deadlib_audio_decode::{DecodeOptions, Reader, open_file};

    const OUTPUT_FRAMES: usize = 8_192;
    const SUFFIX_INPUT_FRAMES: usize = 16_384;
    const FIRST_RECOVERED: u64 = 304_832;

    fn source_frames(reader: &mut Reader, start: u64, frames: usize) -> Vec<i16> {
        reader.seek_frame(start).unwrap();
        assert_eq!(reader.current_frame(), start);
        let mut output = Vec::new();
        let mut packet = Vec::new();
        while output.len() < frames * 2 {
            assert!(reader.read_dec_packet_into(&mut packet).unwrap());
            assert!(!packet.is_empty());
            output.extend_from_slice(&packet);
        }
        output.truncate(frames * 2);
        output
    }

    fn append_reference(
        output: &mut Vec<i16>,
        clock: &mut Vec<(f64, f64)>,
        samples: &[i16],
        timing: &[MusicMapSeg],
        origin: f64,
        source_end: Option<f64>,
    ) {
        for segment in timing {
            assert!(segment.frames > 0);
            let frames = segment.frames as usize;
            let offset = usize::try_from(segment.stream_frame_start).unwrap();
            let start = origin + segment.music_start_sec;
            let step = segment.music_sec_per_frame;
            assert!(step.is_finite() && step > 0.0);
            // A discontinuity can retain only whole output-frame intervals
            // ending inside the verified prefix. Ordinary EOF rendering below
            // deliberately remains the independent, uncapped stage reference.
            let before_end = source_end.map_or(frames, |end| {
                (((end - start).max(0.0) / step).floor() as usize).min(frames)
            });
            let keep = before_end.min(OUTPUT_FRAMES - clock.len());
            output.extend_from_slice(&samples[offset * 2..(offset + keep) * 2]);
            clock.extend((0..keep).map(|frame| ((frame as f64).mul_add(step, start), step)));
            if keep != frames || clock.len() == OUTPUT_FRAMES {
                break;
            }
        }
    }

    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/music/credits.ogg");
    let bytes = std::fs::read(&source).unwrap();
    let mut pages = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        pages.push(offset);
        offset = ogg_page_end(&bytes, offset);
    }
    assert_eq!(offset, bytes.len());
    let mut clean = open_file(&source, DecodeOptions::default()).unwrap();
    assert_eq!(clean.channels, 2);
    let input_hz = clean.sample_rate_hz;
    assert_eq!(input_hz, 44_100);

    // On intact audio, waiting for confirmed source time must preserve the
    // ordinary processed samples and map. WAVE supplies the same input with
    // different packet sizes, the same eight source frames of preroll, and
    // enough following PCM that neither finite cut reaches decoder EOF.
    let healthy_start = ogg_page_granule(&bytes, pages[63]) - 4_097;
    let preroll = deadlib_audio_core::ring::PREROLL_IN_FRAMES;
    let healthy_origin = healthy_start - preroll;
    let healthy_input = source_frames(&mut clean.reader, healthy_origin, SUFFIX_INPUT_FRAMES);
    for output_hz in [input_hz, 48_000] {
        let (reference_pcm, reference_timing) = {
            let fixture = Wav::with_channels(&healthy_input, input_hz, 2);
            render_worker(
                &fixture.0,
                Cut {
                    start_sec: (preroll as f64 + 0.25) / f64::from(input_hz),
                    length_sec: OUTPUT_FRAMES as f64 / f64::from(output_hz),
                    ..Cut::default()
                },
                1.2,
                output_hz,
            )
        };
        let mut expected = Vec::new();
        let mut clock = Vec::new();
        append_reference(
            &mut expected,
            &mut clock,
            &reference_pcm,
            &reference_timing,
            healthy_origin as f64 / f64::from(input_hz),
            None,
        );
        assert_eq!(clock.len(), OUTPUT_FRAMES);
        let (output, timing) = render_worker(
            &source,
            Cut {
                start_sec: (healthy_start as f64 + 0.25) / f64::from(input_hz),
                length_sec: OUTPUT_FRAMES as f64 / f64::from(output_hz),
                ..Cut::default()
            },
            1.2,
            output_hz,
        );
        if let Some(sample) = output[..expected.len()]
            .iter()
            .zip(&expected)
            .position(|(actual, expected)| actual != expected)
        {
            panic!(
                "healthy processed Vorbis/WAVE PCM, hz={output_hz}, sample={sample}: {} != {}",
                output[sample], expected[sample]
            );
        }
        assert!(output[expected.len()..].iter().all(|&sample| sample == 0));
        let mut rendered = 0;
        for segment in timing {
            assert_eq!(segment.stream_frame_start, rendered as i64);
            assert!(segment.frames > 0);
            let frames = segment.frames as usize;
            assert!(rendered + frames <= clock.len());
            for frame in 0..frames {
                let (expected_start, expected_step) = clock[rendered + frame];
                let actual_start =
                    (frame as f64).mul_add(segment.music_sec_per_frame, segment.music_start_sec);
                assert!(
                    (actual_start - expected_start).abs() < 1e-10,
                    "healthy processed Vorbis/WAVE clock, hz={output_hz}, output={}: {actual_start} != {expected_start}",
                    rendered + frame
                );
                assert!((segment.music_sec_per_frame - expected_step).abs() < 1e-12);
            }
            rendered += frames;
        }
        assert_eq!(rendered, OUTPUT_FRAMES);
        deadlib_audio_core::stop_music_track();
    }

    // Short prefixes exercise a sinc drain and SOLA's initially source-spaced
    // window; the long one exercises buffered SOLA output. Terminal cases must
    // retain only the verified prefix, with no synthetic pad timestamps.
    for (prefix_frames, output_hz, rate, terminal) in [
        (257, 48_000, 1.0, false),
        (257, 44_100, 1.2, false),
        (4_097, 44_100, 1.2, false),
        (257, 48_000, 1.0, true),
        (257, 44_100, 1.2, true),
    ] {
        let lost = if terminal { pages.len() - 2 } else { 64 };
        let lower = ogg_page_granule(&bytes, pages[lost - 1]);
        let start = lower - prefix_frames as u64;
        let preroll = deadlib_audio_core::ring::PREROLL_IN_FRAMES;
        let prefix_origin = start - preroll;
        let prefix_input = source_frames(
            &mut clean.reader,
            prefix_origin,
            prefix_frames + preroll as usize,
        );
        let (prefix_pcm, prefix_timing) = {
            let fixture = Wav::with_channels(&prefix_input, input_hz, 2);
            render_worker(
                &fixture.0,
                Cut {
                    start_sec: (preroll as f64 + 0.25) / f64::from(input_hz),
                    ..Cut::default()
                },
                rate,
                output_hz,
            )
        };
        let healthy_end = lower as f64 / f64::from(input_hz);
        let mut expected = Vec::new();
        let mut clock = Vec::new();
        append_reference(
            &mut expected,
            &mut clock,
            &prefix_pcm,
            &prefix_timing,
            prefix_origin as f64 / f64::from(input_hz),
            Some(healthy_end),
        );
        let kept_prefix = clock.len();
        assert!(kept_prefix > 0 && kept_prefix < OUTPUT_FRAMES);
        let (last_start, last_step) = clock[kept_prefix - 1];
        assert!(last_start + last_step <= healthy_end + 1e-10);

        if !terminal {
            let suffix_input =
                source_frames(&mut clean.reader, FIRST_RECOVERED, SUFFIX_INPUT_FRAMES);
            let (suffix_pcm, suffix_timing) = {
                let fixture = Wav::with_channels(&suffix_input, input_hz, 2);
                render_worker(
                    &fixture.0,
                    Cut {
                        length_sec: OUTPUT_FRAMES as f64 / f64::from(output_hz),
                        ..Cut::default()
                    },
                    rate,
                    output_hz,
                )
            };
            // Recovery starts a fresh stage at the first trustworthy PCM.
            // Its unavailable preceding samples cannot supply sinc/SOLA preroll.
            append_reference(
                &mut expected,
                &mut clock,
                &suffix_pcm,
                &suffix_timing,
                FIRST_RECOVERED as f64 / f64::from(input_hz),
                None,
            );
            assert_eq!(clock.len(), OUTPUT_FRAMES);
            assert_eq!(
                clock[kept_prefix].0,
                FIRST_RECOVERED as f64 / f64::from(input_hz)
            );
        }

        let mut damaged = bytes[..pages[lost]].to_vec();
        damaged.extend_from_slice(&bytes[pages[lost + 1]..]);
        let fixture = Ogg::new(&damaged);
        let start_sec = (start as f64 + 0.25) / f64::from(input_hz);
        assert_eq!((start_sec * f64::from(input_hz)).floor() as u64, start);
        let (output, timing) = render_worker(
            &fixture.0,
            Cut {
                start_sec,
                length_sec: OUTPUT_FRAMES as f64 / f64::from(output_hz),
                ..Cut::default()
            },
            rate,
            output_hz,
        );
        if let Some(sample) = output[..expected.len()]
            .iter()
            .zip(&expected)
            .position(|(actual, expected)| actual != expected)
        {
            panic!(
                "processed play-through PCM, prefix={prefix_frames}, hz={output_hz}, rate={rate}, terminal={terminal}, sample={sample}: {} != {}",
                output[sample], expected[sample]
            );
        }
        assert!(output[expected.len()..].iter().all(|&sample| sample == 0));

        let mut rendered = 0;
        let mut saw_jump = false;
        for segment in timing {
            assert_eq!(segment.stream_frame_start, rendered as i64);
            assert!(segment.frames > 0);
            let frames = segment.frames as usize;
            assert!(
                rendered + frames <= clock.len(),
                "processed tail exceeded verified audio"
            );
            if rendered < kept_prefix {
                assert!(
                    rendered + frames <= kept_prefix,
                    "processing map crossed a hole"
                );
            } else {
                saw_jump |= rendered == kept_prefix;
            }
            for frame in 0..frames {
                let (expected_start, expected_step) = clock[rendered + frame];
                let actual_start =
                    (frame as f64).mul_add(segment.music_sec_per_frame, segment.music_start_sec);
                assert!(
                    (actual_start - expected_start).abs() < 1e-10,
                    "processed source clock, prefix={prefix_frames}, hz={output_hz}, rate={rate}, terminal={terminal}, output={}: {actual_start} != {expected_start}",
                    rendered + frame
                );
                assert!((segment.music_sec_per_frame - expected_step).abs() < 1e-12);
            }
            rendered += frames;
        }
        assert_eq!(rendered, clock.len());
        assert_eq!(saw_jump, !terminal);
        deadlib_audio_core::stop_music_track();
    }
}

fn eos_only_cuts_finish_without_guessing_a_source_clock() {
    use deadlib_audio_decode::{DecodeOptions, open_file};

    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/music/credits.ogg");
    let bytes = std::fs::read(&source).unwrap();
    let mut pages = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        pages.push(offset);
        offset = ogg_page_end(&bytes, offset);
    }
    assert_eq!(offset, bytes.len());
    let lost = pages.len() - 2;
    let lost_start = pages[lost];
    let lost_end = pages[lost + 1];
    let lower = ogg_page_granule(&bytes, pages[lost - 1]);
    assert_ne!(bytes[lost_end + 5] & 4, 0, "the only survivor must be EOS");
    let opened = open_file(&source, DecodeOptions::default()).unwrap();
    assert_eq!(opened.channels, 2);
    let hz = opened.sample_rate_hz;
    assert!(lower > u64::from(hz));

    for corrupt_checksum in [false, true] {
        let mut changed = bytes.clone();
        if corrupt_checksum {
            changed[lost_start + 22] ^= 1;
        } else {
            drop(changed.drain(lost_start..lost_end));
        }
        let fixture = Ogg::new(&changed);
        // The worker seeks eight frames before the audible cut. The first two
        // cuts therefore begin pre-roll in healthy audio; both still need the
        // audible target checked against the unresolved final hole.
        for delta in [1, 7, 8, 9, 1] {
            let target = lower + delta;
            let start_sec = (target as f64 + 0.25) / f64::from(hz);
            // Preserve the worker's floor convention while avoiding a division
            // round-off that would move this specific boundary test backward.
            assert_eq!((start_sec * f64::from(hz)).floor() as u64, target);
            assert_empty_replacement(
                &fixture.0,
                Cut {
                    start_sec,
                    length_sec: 2_048.0 / f64::from(hz),
                    ..Cut::default()
                },
                hz,
                false,
            );
        }
        // The seek already clamps this audible cut to EOF. With no source
        // input, a converter must not manufacture a padded block or timing map.
        // Retain the same active/queued old audio and transport-reuse checks.
        const OUTPUT_HZ: u32 = 48_000;
        assert_ne!(
            hz, OUTPUT_HZ,
            "fixture must exercise sample-rate conversion"
        );
        assert_empty_replacement(
            &fixture.0,
            Cut {
                start_sec: (lower as f64 + 1.25) / f64::from(hz),
                length_sec: 2_048.0 / f64::from(OUTPUT_HZ),
                ..Cut::default()
            },
            OUTPUT_HZ,
            false,
        );
    }
}
