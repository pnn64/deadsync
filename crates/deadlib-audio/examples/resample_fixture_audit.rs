//! Emit production SFX output as little-endian PCM for cross-revision comparison.
//! Run from the repository root:
//! cargo run --release -p deadlib-audio --example resample_fixture_audit -- target/resample-audit/baseline
use deadlib_audio::stream::{OutputFormat, load_and_resample_sfx};
use deadlib_audio_decode::DecodeOptions;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let destination = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("missing output directory")?,
    );
    std::fs::create_dir_all(&destination)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixtures = [
        ("assist", "assets/sounds/assist_tick.ogg"),
        ("change", "assets/sounds/change.ogg"),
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
            "mono",
            "crates/deadlib-audio/decode/vorbis/tests/fixtures/mono.ogg",
        ),
        (
            "stereo",
            "crates/deadlib-audio/decode/vorbis/tests/fixtures/stereo.ogg",
        ),
        (
            "surround",
            "crates/deadlib-audio/decode/vorbis/tests/fixtures/surround.ogg",
        ),
        (
            "eight-channel",
            "crates/deadlib-audio/decode/vorbis/tests/fixtures/eight-channel.ogg",
        ),
    ];
    for (name, path) in fixtures {
        let opened = deadlib_audio_decode::open_file(&root.join(path), DecodeOptions::default())?;
        let source_rate = opened.sample_rate_hz;
        drop(opened);
        for (rate, channels) in [(32_000, 1), (44_100, 2), (48_000, 2), (96_000, 6)] {
            if rate == source_rate {
                continue;
            }
            let pcm = load_and_resample_sfx(
                &root.join(path),
                OutputFormat {
                    channels,
                    sample_rate_hz: rate,
                },
                DecodeOptions::default(),
            )?;
            let mut out = BufWriter::new(std::fs::File::create(
                destination.join(format!("{name}-{rate}-{channels}.pcm")),
            )?);
            for sample in pcm.iter() {
                out.write_all(&sample.to_le_bytes())?;
            }
            out.flush()?;
            println!("{name},{source_rate},{rate},{channels},{}", pcm.len());
        }
    }
    Ok(())
}
