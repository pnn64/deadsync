//! Cross-revision audit of the actual decoder-worker stages, without an audio device.
use super::MusicStages;
use deadlib_audio_decode::{DecodeOptions, open_file};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

fn drain(stages: &mut MusicStages, output: &mut impl Write) {
    let mut chunk = Vec::new();
    while let Some(step) = stages.pull(&mut chunk, 2).unwrap() {
        assert!(step.is_finite() && step > 0.0);
        output.write_all(&step.to_bits().to_le_bytes()).unwrap();
        output
            .write_all(&(chunk.len() as u64).to_le_bytes())
            .unwrap();
        for sample in &chunk {
            output.write_all(&sample.to_le_bytes()).unwrap();
        }
    }
}

/// Run twice (before/after changing a resampler) with DEADSYNC_RESAMPLE_AUDIT_DIR
/// set to different directories and compare every generated .stream file.
#[test]
#[ignore = "cross-revision audio and source-time capture; requires DEADSYNC_RESAMPLE_AUDIT_DIR"]
fn music_stage_fixture_audit() {
    let destination = PathBuf::from(
        std::env::var_os("DEADSYNC_RESAMPLE_AUDIT_DIR").expect("audit output directory"),
    );
    std::fs::create_dir_all(&destination).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixtures = [
        ("music", "assets/music/credits.ogg"),
        (
            "mp3",
            "crates/deadlib-audio-decode/tests/fixtures/timeline.mp3",
        ),
        (
            "opus",
            "crates/deadlib-audio-decode/tests/fixtures/silk-history.opus",
        ),
        (
            "surround",
            "crates/deadlib-audio/decode/vorbis/tests/fixtures/surround.ogg",
        ),
    ];
    for (name, path) in fixtures {
        let opened = open_file(&root.join(path), DecodeOptions::default()).unwrap();
        let (channels, source_hz) = (opened.channels, opened.sample_rate_hz);
        let mut reader = opened.reader;
        let mut input = Vec::new();
        let mut packet = Vec::new();
        while input.len() < 65_536 * channels && reader.read_dec_packet_into(&mut packet).unwrap() {
            input.extend_from_slice(&packet);
        }
        assert!(!input.is_empty());
        input.truncate((input.len() / channels).min(65_536) * channels);
        for output_hz in [source_hz, 48_000, 32_000] {
            let mut out = BufWriter::new(
                std::fs::File::create(destination.join(format!("{name}-{output_hz}.stream")))
                    .unwrap(),
            );
            let mut stages = MusicStages::new(channels, source_hz, output_hz);
            for (rate, preserve_pitch) in [
                (1.0, false),
                (0.8, false),
                (1.2, false),
                (0.5, true),
                (1.2, true),
                (2.0, false),
                (0.05, false),
                (8.0, false),
            ] {
                stages.set_rate(rate, preserve_pitch).unwrap();
                stages.reset();
                if stages.is_direct() {
                    continue;
                }
                // Limit the extreme slow-rate case to avoid generating minutes
                // of artificial output; still exercise its startup and EOF.
                let frames = if rate == 0.05 { 2048 } else { 65_536 };
                let samples = &input[..input.len().min(frames * channels)];
                for packet in samples.chunks(997 * channels) {
                    stages.push(packet);
                    drain(&mut stages, &mut out);
                }
                stages.finish();
                drain(&mut stages, &mut out);
            }
            // Switch between converter ratios and SOLA modes while data is
            // buffered; compare the returned source-time steps as well as PCM.
            stages.reset();
            for (index, packet) in input.chunks(4093 * channels).enumerate() {
                let (rate, preserve_pitch) =
                    [(1.2, false), (0.8, false), (0.5, true), (2.0, false)][index % 4];
                stages.set_rate(rate, preserve_pitch).unwrap();
                stages.push(packet);
                drain(&mut stages, &mut out);
            }
            stages.finish();
            drain(&mut stages, &mut out);
            out.flush().unwrap();
        }
    }
}
