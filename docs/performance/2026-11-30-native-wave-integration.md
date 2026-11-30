**Native WAVE integration and Lua Sound duration — 2026-11-30**

The engine now uses `deadlib-audio-decode-wav` through its decoder adapter for file audio, embedded audio, duration and frame seeking. This closes the missing WAVE dependency in the normal production graph alongside Ogg, Vorbis, MP3, FLAC and Opus. The duplicate engine RIFF parser has been removed. The native crate has no production dependencies; Rubato remains the resampler. Symphonia is absent from the normal production graph.

The native reader owns container validation, data/frame accounting, segmented wavl behavior and seeks. Native ADPCM decoding is reused through `AdpcmReader::from_reader`, without rescanning the file. The adapter retains the game's established PCM16 quantization: integer shifts, float scale/rounding/clipping and nonfinite-to-silence behavior. RIFF/RIFX PCM and float, extensible valid bits, RF64/BW64 lengths, MS/IMA ADPCM (including the tested 3-bit IMA path), segmented silence and ADPCM fact trimming are covered by explicit adapter fixtures. Supported combinations follow the native decoder's validation.

Opening still primes a complete packet while exposing frame zero until that packet is delivered. Failed packet reads preserve the caller's prior output and exposed frame cursor. Native truncation is mapped to the existing UnexpectedEof I/O contract. Default native construction remains strict. The adapter explicitly opts into recovery only when complete headers precede a final flat data payload whose padded advertised extent ends at the declared form boundary; physical EOF inside that payload is deferred until reading. Advertised frames remain intact. Missing metadata, nonfinal data, segmented indexing and missing padding alone are rejected.

The new buffered callback lends complete contiguous packets directly to conversion and falls back to reusable scratch for short buffers or segmented audio. Long PCM buffers are aligned at the audio cursor and hold a whole number of 4096-frame packets. The native reader caches validated PCM frame geometry after timeline validation. These changes avoid redundant packet copies and format parsing while retaining packet boundaries, read failure state and seek recovery.

Review also found a pre-existing native metadata bug: a successful metadata read could clear a failed audio reader even though its physical cursor had partially advanced. Metadata reads now preserve the prior failure state; an explicit successful audio seek remains required. A regression test covers this.

Lua Sound duration now calls the same game duration facade and MP3 decode policy as playback. The production-probe regression prepares the actual MP3 Sound PCM and checks 108,288 frames at 44,100 Hz (approximately 2.455510 seconds). The previous default-policy probe reported 2.4 seconds.

Validation completed on Windows:

- 227 passed, zero failed, one existing ignored test across native WAVE, decoder adapter and audio runtime; 38 test suites including empty doc-test suites.
- One Lua regression passed. The two relevant original architecture tests passed using a standalone rustc test build.
- The final benchmark compared full PCM16 vectors to the frozen committed adapter for all six generated files before taking timings.
- Complete PCM also matched on assets/sounds/tear.wav (37,926 samples) and the existing full-pcm16.wav corpus file (5,784,278 samples).
- New native tests cover strict/explicit truncation, direct borrowing, buffering and interruptions, failed reads, metadata recovery, seek recovery, encoded-reader rejection and codec-wrapper reuse. Adapter tests exercise file and embedded entry points, duration, pending output, exact seek positions and EOF.
- Independent source review and git diff --check passed before committing. These checks do not imply physical-device validation.
- All changed WAVE source/test files pass rustfmt --check. A whole-file check of song_lua.rs reports two pre-existing line-wrapping differences in untouched code (movie_dimensions and theme_combo_font_directory); modified hunks are not flagged.

The final bounded timing check uses the committed WAVE adapter from `e5614689fa4cb2e6511fb9a6650647ea2d077ab1`. Its frozen source blob matches `0e4b1f582cbdd511b594fc6d446896bfa17f8cea`. Both implementations are compiled into one release executable with the same compiler/settings: Rust 1.100.0, x86_64 MSVC, opt-level 3, LTO, one codegen unit, panic abort and the repository's static CRT option. The host is an Intel Xeon E5-2696 v4; the process is pinned to affinity mask 0x10. The JSON contains source, executable and fixture SHA-256 hashes.

Long fixtures contain 30 seconds of stereo audio at 48 kHz; the short fixture contains 20 ms. Each of five rounds uses three warmups, 101 duration/open measurements and 31 seek measurements per implementation. Full decoding uses 31 before/current pairs with the order alternating for every pair and the initial order reversing each round. Other metrics alternate implementation blocks by round. Reported values are medians of the five round medians. Positive elapsed change means slower.

Full decode, including open, priming, packet conversion and close:

| Fixture | Committed adapter (ms) | Native adapter (ms) | Elapsed change |
|---|---:|---:|---:|
| pcm16-short.wav | 0.0923 | 0.1054 | +14.19% |
| pcm16-long.wav | 2.3171 | 2.4929 | +7.59% |
| pcm24-long.wav | 5.6710 | 5.7286 | +1.02% |
| pcm32-long.wav | 4.6930 | 4.7401 | +1.00% |
| float32-long.wav | 8.0136 | 8.0221 | +0.11% |
| float64-long.wav | 14.4487 | 14.6595 | +1.46% |

Opening, including native validation, first-packet decoding and close:

| Fixture | Committed adapter (ms) | Native adapter (ms) | Elapsed change |
|---|---:|---:|---:|
| pcm16-short.wav | 0.0919 | 0.1066 | +16.00% |
| pcm16-long.wav | 0.1302 | 0.1597 | +22.66% |
| pcm24-long.wav | 0.0849 | 0.1013 | +19.32% |
| pcm32-long.wav | 0.0811 | 0.0977 | +20.47% |
| float32-long.wav | 0.0891 | 0.1058 | +18.74% |
| float64-long.wav | 0.0974 | 0.1149 | +17.97% |

This integration has a measured performance cost. PCM16 long is about 7.6% slower in the final paired screen (approximately 0.176 ms more for 30 seconds of audio), while the other long formats differ by approximately +0.1% to +1.5%. The short PCM16 fixture takes approximately 13 microseconds more end to end. Opening adds approximately 15–30 microseconds; metadata-only duration adds approximately 17–20 microseconds. These are elapsed-time observations on this host, not a claim of statistical significance or a broad corpus result.

An initial candidate copied every packet and measured approximately +25.9% long PCM16 decode time. A later short run suggested the large cost was gone, but longer checks still found a residual regression. The final implementation fixes the unnecessary copies and repeated format validation; it does not establish full PCM16 performance parity. Diagnostic rows are retained separately in the JSON so they cannot be confused with the final per-pair measurement. Further PCM16 profiling remains a possible optimization follow-up.

Commands used for the affected validation:

```powershell
cargo test --offline -q -p deadlib-audio-decode-wav -p deadlib-audio-decode -p deadlib-audio
cargo test --offline -p deadsync-shell --lib sound_length_matches_prepared_mp3_timeline -- --test-threads=1
$env:CARGO_MANIFEST_DIR = (Get-Location).Path
rustc --edition 2024 --test tests/architecture_boundaries.rs -o target/native-wave-integration-20261130/architecture-tests.exe
target/native-wave-integration-20261130/architecture-tests.exe audio_machinery_is_engine_owned_and_playback_policy_is_game_owned --exact
target/native-wave-integration-20261130/architecture-tests.exe mp3_timeline_policy_is_selected_by_the_game --exact
cargo tree --offline --locked -p deadsync --edges normal --prefix none
git diff --check
```

The retained benchmark is under `target/native-wave-integration-20261130`. The companion JSON includes the exact harness sources, Cargo manifest/lock and scripts under `reproduction.files_utf8`; those files can be restored at their listed paths. Restore `bench/before.rs` from the baseline commit. The preparation mode generates the deterministic fixtures if the fixture directory does not yet exist.

```powershell
cargo build --offline --release --manifest-path target/native-wave-integration-20261130/bench/Cargo.toml
& 'target/native-wave-integration-20261130/measure.ps1' -Label paired
python target/native-wave-integration-20261130/summarize.py target/native-wave-integration-20261130/paired.csv
target/native-wave-integration-20261130/bench/target/release/native-wave-integration-check.exe --compare assets/sounds/tear.wav target/audio-decoder-ab/corpus/full-pcm16.wav
```

The two pre-existing Vorbis performance reports and pending Vorbis/playback changes are separate. Their broader libvorbis oracle, seek-window and corpus checks were not repeated here. Missing-final-EOS Ogg recovery, combined legacy-granule/page-damage behavior, remaining Vorbis/FFmpeg performance gaps and physical device-clock validation remain open. Linux/macOS runtime playback and real output-device latency/jitter were not tested in this pass.
