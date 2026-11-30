# Native Vorbis recovery, 2026-11-30

The native adapter now plays the verified audio prefix when the final Ogg page is missing, truncated, or rejected by its checksum. It also retains valid audio with missing granule timestamps anywhere in a file, including streams that have both missing timestamps and damaged or missing audio pages.

The baseline is `bbe53a8b5` (`feat(audio): wire native WAVE decoding and align Lua durations`), following `2a753b6f2` (`perf(audio): optimize Vorbis residue and fix playback edge cases`). Both earlier changes were committed before this recovery work. These results were collected from the recovery working tree before its commit. Source and binary hashes, individual results, commands, and reproduction helper sources are retained in [the results JSON](2026-11-30-vorbis-recovery-results.json).

## Behavior and implementation

The native crate exposes two explicit recovery entry points:

- `OggLinearReader::try_open_recovering` opens a single logical stream and records the last verified page it may play.
- `VorbisIndex::probe_recovered_duration` uses the same scan and source clock for duration queries.

The normal indexed and bounded opening paths remain first. The exceptional fallback scans forward, validates headers strictly, and permits checksum losses or forward page-sequence gaps after setup. It retains complete packets and the preceding decoded block needed for overlap. A missing timestamp does not discard verified audio. After a page hole, recovery waits for a later known timestamp to restore the source clock.

The application adapter explicitly enables missing-granule compatibility for playback, seeks, and both halves of parallel loading. Its earlier 64 KiB classifier still controls the legacy preview policy, but no longer limits which audio pages can retain missing timestamps. The existing legacy fixture still returns `None` for preview snapping. When only recovery can establish a playable prefix, preview also returns `None`, preserving the requested cut instead of inventing a packet boundary.

Missing EOS retains complete overlap frames through the last verified page. An unfinished final packet or unverified partial page contributes no PCM. Playback and recovery searches stop at the recorded verified endpoint; a missing sparse seek anchor can fall back to decoding from the beginning. CRC resynchronization scans through false capture patterns inside corrupt bytes, while a bounded reader prevents scan lookahead from entering the incomplete tail during playback.

Generic strict container, streaming, and indexed defaults remain strict. Header checksum failures, backward or duplicate sequences, invalid framing at established page boundaries, inconsistent codec timing, junk partial tails, and non-EOF I/O errors remain errors. No DSP arithmetic, dependency, CPU requirement, or Rust `unsafe` code was added.

### Duration after interior damage

After a known timestamp restores the clock, declared duration and the frame hint retain the source span. Actual emitted PCM is shorter where pages are missing. The application cursor counts emitted frames, and recovery does not insert silence. If no later timestamp exists, it cannot infer the duration of missing audio: the endpoint uses surviving overlap and the last established clock.

The 62 successfully recovered matrix cases also passed independent metadata checks against the original assets' final or preceding granule: duration bits and frame hints match that source-clock endpoint, and the final application cursor equals the emitted PCM frame count.

## Damaged-file comparison

The matrix contains 66 deterministic mutations of five bundled assets. Each asset has six ending variants: dropped final page, partial fixed header, partial lacing, partial payload, cleared EOS flag with repaired CRC, and bad final CRC. The four longer assets also have nine variants involving early or late unknown granules, interior CRC or page losses, missing endings, and an unknown granule immediately after a hole.

| Outcome | Committed baseline | Recovery candidate |
|---|---:|---:|
| Reached EOF | 4 | 62 |
| Failed to open | 46 | 4 |
| Failed during decoding | 16 | 0 |
| Candidate EOF output byte identical to sequential libvorbis | — | 62 of 62 |

This adds successful playback for 58 cases. It does not claim that every malformed Ogg layout is recoverable.

The recovered prefix lengths below apply to the missing, partial-header, partial-lacing, partial-payload, and bad-checksum final-page cases. Native PCM equals the sequential libvorbis reference in every case.

| Asset | Retained frames | Channels | Sample rate |
|---|---:|---:|---:|
| `music/credits.ogg` | 2,885,824 | 2 | 44,100 Hz |
| `music/SRPG10-GameOver.ogg` | 7,390,656 | 2 | 48,000 Hz |
| `media/openitg/ranking.ogg` | 1,971,648 | 2 | 48,000 Hz |
| `media/stepmania-395/training.ogg` | 997,248 | 2 | 44,100 Hz |
| `sounds/boom.ogg` | 15,424 | 1 | 44,100 Hz |

The four remaining open errors are EOS-flag-cleared variants of Credits, SRPG10, Ranking, and Training. Their retained final granule includes EOS trimming and disagrees with the decoded position of an ordinary non-EOS page. Recovery continues to reject that inconsistency. Sequential libvorbis emits the untrimmed overlap, while the archived adapter retains the old trimmed endpoint; those are different recovery policies. The Boom flag-clear case has no conflicting end trim and succeeds with 17,152 frames.

### Reference mode

The pinned C oracle adds `oggpcm16recover`, which uses `OV_CALLBACKS_STREAMONLY_NOCLOSE`, emits signed little-endian PCM16, continues specifically on `OV_HOLE`, and reports its hole count to stderr. Other negative decode statuses fail. Existing oracle modes are unchanged.

A seekable reference that calls `ov_pcm_seek(0)` is unsuitable for this retained-audio comparison: with the early missing-granule Boom fixture, it skips the first audio page and produces only 704 frames. Sequential decoding retains 17,152. The new mode therefore performs no initial seek or metadata-total shortcut. Valid-file parity still uses the original `oggpcm16` mode.

## Validation

- **265 normal tests passed, zero failed, no warnings** across `deadlib-audio-decode-vorbis`, `deadlib-audio-decode`, `deadlib-audio`, and `deadsync-audio-stream`.
- The new external-oracle test passed separately, comparing seven cases, including deferred-anchor SRPG10 with combined damage. The normal suite lists 90 ignored tests; one is this newly executed oracle test, leaving the 89 pre-existing manual/external tests unexecuted.
- Nine native regression tests cover complete-stream trimming, missing or partial endings, unfinished packets, unknown granules without a sparse anchor, repeated seeks, strict errors, I/O failures, overlap across holes, unknown tails, false page captures, and a reader that fails if playback crosses the verified endpoint.
- Six adapter regression tests cover actual bundled audio, source-clock duration, contiguous emitted-frame cursors, repeated healthy-interval seeks, the legacy preview decision, deferred anchors, a missing ending after an earlier hole, and successful parallel loading through a late missing timestamp.
- **589 valid files and 9,012 seek windows remain byte identical to libvorbis:** 60 bundled files / 1,074 windows; 528 pinned upstream files / 7,920 windows; one historical floor0 file / 18 windows. The harness also checks sequential cursors and available parallel-load output.
- **All 61 duration, preview-snap, and seek timing records match** both a fresh committed baseline and the previous recorded validation, including the legacy missing-granule fixture.
- The old damage reports are unchanged: 52 sequential cases, 432 direct-seek records, and 432 snapped-seek records. They still contain the existing **87 direct-seek and 11 snapped-seek differences** from the archived adapter. The new work does not resolve or reclassify those differences.

New damaged-file PCM checks are sequential. The focused seek tests compare exact slices for intact prefixes and healthy intervals around shared damage; they do not establish parity for arbitrary positions inside missing audio.

## Valid-file performance sanity check

The fresh baseline and candidate used the same release harness and Windows host, pinned to affinity mask `0x10`. Builds and correctness runs completed before timing. Each process warms the operation, then reports its median of 15 duration/open measurements, seven preview measurements, and three full decodes. The four-file screen uses three process medians per version in alternating order.

| File | Baseline full decode | Candidate full decode | Change | Baseline open | Candidate open |
|---|---:|---:|---:|---:|---:|
| Credits | 99.1668 ms | 96.7706 ms | −2.42% | 1.1843 ms | 1.2046 ms |
| SRPG10 | 238.2577 ms | 237.1027 ms | −0.48% | 1.1695 ms | 1.1500 ms |
| Company | 7.4994 ms | 7.7100 ms | +2.81% | 0.8915 ms | 0.9317 ms |
| Boom | 1.3846 ms | 1.3728 ms | −0.85% | 0.9393 ms | 0.9422 ms |

Company's initial increase prompted one focused recheck with three ABBA groups, or six process medians per version. Full decode was **7.53965 → 7.56620 ms (+0.35%, 26.55 µs)**; opening was **0.97115 → 0.98215 ms (+1.13%, 11.00 µs)**. Its duration probe increased 7.00 µs and preview decreased 50.15 µs in that recheck. Both the initial screen and the recheck are retained in the JSON.

These are a narrow sanity check, with run-to-run and code-layout variability. They do not establish an additional throughput optimization, replace the prior full performance corpus, or provide a new comparison with FFmpeg.

## Reproduction

Run the checked-in regressions from the repository root:

```powershell
cargo test --offline -p deadlib-audio-decode-vorbis --test recovery
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery
cargo test --offline -p deadlib-audio-decode-vorbis -p deadlib-audio-decode -p deadlib-audio -p deadsync-audio-stream

cmake --build target/deadlib-audio-reference/vorbis-oracle-build --config Release --target deadlib_vorbis_oracle --parallel 4
$env:DEADLIB_LIBVORBIS_ORACLE = (Resolve-Path target/deadlib-audio-reference/vorbis-oracle-build/Release/deadlib_vorbis_oracle.exe).Path
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery recovery_pcm16_matches_pinned_libvorbis -- --ignored --nocapture
```

The JSON embeds the diagnostic Rust harness and Python sources for the 66-case matrix, valid corpus, timing comparison, older recovery reports, and paired timing runs. The local run used:

```powershell
cargo build --offline --release --manifest-path target/audio-decoder-ab/vorbis-linear-open/worktree-verified/Cargo.toml --bins
python target/audio-decoder-ab/recovery-20261130/check-pcm.py
python target/audio-decoder-ab/recovery-20261130/check-timing.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/codec-timing-audit.exe after
python target/audio-decoder-ab/recovery-20261130/check-existing-damage.py
python target/audio-decoder-ab/recovery-20261130/bench-valid.py
python target/audio-decoder-ab/recovery-20261130/bench-valid.py company
```

`check-cases.py` regenerates the deterministic mutations and captures baseline outcomes. The baseline executables were built from `bbe53a8b5` before editing the recovery implementation and copied into the recorded baseline directory. When recreating the harness in another checkout, update its absolute Cargo dependency path and build each version against its corresponding source tree. The reference build uses the existing pinned Ogg/Vorbis sources through the checked-in oracle CMake configuration.

## Remaining work and limits

The four inconsistent EOS-flag cases, existing damaged-seek differences, remaining FFmpeg performance gaps, and physical device-clock validation remain. This work does not validate audible-device timing, driver buffering, jitter, or clock drift.

The exceptional recovery fallback currently handles one logical Vorbis stream. Chained or multiplexed damaged layouts are not covered. Opening an exceptional file requires a forward scan, and a seek without a usable sparse anchor may require decoding from the start. The new damaged matrix covers five mono/stereo assets and targeted synthetic cases, not every possible malformed container.
