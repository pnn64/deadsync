# Native Vorbis packet snapping after page loss, 2026-12-01

Native Vorbis packet snapping now selects a surviving boundary after restoring its source clock. This fixes practice-playback start choices after a missing or checksum-damaged Ogg page. The baseline is `f5095e4c5d5f31c3f681c84f6bfc0dbdff7f2cbd` (`fix(audio): align Vorbis seeks after page loss`). The follow-up fixes all 72 incorrect results reproduced in a 136-request matrix and preserves the 64 results that already matched the expected policy.

[The results JSON](2026-12-01-vorbis-preview-recovery-results.json) contains every before/after snap request, source and binary hashes, validation records, raw performance samples, historical metadata reports, and the private reproduction sources. Measurements were collected on the same Windows host before this follow-up was committed. The report date uses Europe/Paris; local file timestamps may show November 30 in UTC.

The defect was in `probe_preview_start` in `crates/deadlib-audio/decode/vorbis/src/seek_playback.rs`. After a page sequence gap, it could choose a packet using the old clock and then restore only the running clock from the surviving page's granule. The selected boundary still used the old clock. Depending on the target, this returned a boundary inside unavailable audio or skipped an earlier healthy boundary.

The corrected probe resets recovery candidates on each transport gap, discards the first complete surviving audio packet as overlap pre-roll, and counts subsequent packet spans. A verified non-EOS granule anchors those spans before the probe chooses the first eligible boundary. It skips an unavailable leading continued packet, handles an anchor page containing only pre-roll, rejects backward sequence changes, and checks a selected boundary against the verified stream end. Only a transport gap uses the new scratch vector; its allocation is fallible and bounded to 255 entries. The existing 16-page search bound remains. The ordinary path adds no heap allocation, and the change adds no DSP arithmetic, dependency, CPU requirement, or unsafe code.

An EOS timestamp can combine a source position with final packet trimming. When it is the only anchor after a hole, the probe now declines the snap instead of guessing the surviving packet's start. Unknown completed granules encountered during a snap retain the existing no-snap policy. A known earlier region can still snap without visiting a later unknown page. These policies allow the caller to retain its requested start; they do not establish a new PCM recovery policy for ambiguous EOS-only seeks.

The public preview clock retains its historical priming offset. For request `N = ceil(seconds * sample_rate)`, the probe searches retained frames at `N.saturating_sub(P)` and returns `(boundary + P) / sample_rate`, where `P` is half the first accepted audio block size. The pinned libvorbis packet oracle independently reports a first block size of 256 with zero emitted PCM for all four sources here, establishing `P = 128`. Changing that convention would change valid-file timing; this patch preserves it.

The first independently decodable retained frame and the corresponding first legacy snap boundary are:

| Asset | Lost physical page, zero based | First clean retained frame | First safe legacy snap boundary |
|---|---:|---:|---:|
| Credits | 64 | 304,832 | 304,960 |
| SRPG10-GameOver | 17 | 772,672 | 772,800 |
| Ranking | 47 | 218,432 | 218,560 |
| Training | 8 | 93,824 | 93,952 |

For example, Credits request 299,072 previously snapped to 299,072, inside the missing interval. It now snaps to 304,960. Packet endpoints come from the intact seekable libvorbis reference. The Training case also skips the first survivor's incomplete continued packet before selecting pre-roll. Checks use both deleted pages and corrupted CRCs.

The matrix covers 32 mutated files and 136 ordered requests:

| Policy exercised | Requests | Baseline incorrect | Updated incorrect |
|---|---:|---:|---:|
| Known non-EOS survivor anchor | 88 | 64 | 0 |
| Early missing completed granule plus page loss | 16 | 0 | 0 |
| Missing survivor granule plus page loss | 16 | 0 | 0 |
| Only EOS remains after the loss | 16 | 8 | 0 |
| Total | 136 | 72 | 0 |

This matrix verifies boundary decisions and no-snap results. Its recorded direct packet metadata is diagnostic; it is not a PCM comparison for every request. Separate adapter tests compare complete 1,024-frame PCM windows after returned snaps on all four sources, with both damage types. They also verify that intact missing-granule files and the combined damaged variants remain openable when snapping returns no boundary.

The application's `snap_music_start_sec` wrapper is currently used by practice playback. Ordinary song-wheel previews queue their sample start directly and take a different path. The practice wrapper accepts a forward snap only when it is at most 250 ms ahead. It otherwise retains the requested start. Practice stores that time as `f32` and widens it to `f64` when queuing the cut; the worker floors the source-frame calculation. That existing quantization is preserved, so a rounded metadata boundary is not always the exact first audible frame.

The worker regression exercises the actual wrapper, the same narrowing and widening, and the decoder worker and renderer. Credits accepts its short forward snap. SRPG10 rejects a snap beyond 250 ms and keeps the requested time; the actual damaged-file seek still clamps forward to the first decodable frame. Both cases compare 2,048 output frames against intact PCM, check the first source timestamp and contiguous timing maps, preserve the requested output duration, and verify silence afterward. The existing direct-seek case is retained for both assets. These tests use no audio device or wall-clock sleeps.

Fresh validation completed successfully:

- **275 normal tests passed, zero failed**, across `deadlib-audio-decode-vorbis`, `deadlib-audio-decode`, `deadlib-audio`, and `deadsync-audio-stream`, with no compiler warnings.
- The existing seven-case pinned-libvorbis external-oracle test passed separately. The normal suite reports 90 ignored tests; one is that separately executed test, leaving 89 pre-existing manual/external tests unexecuted.
- Four new native tests cover restored packet clocks, repeated and clean queries, continued packets, an anchor page containing only pre-roll, EOS-only refusal, backward sequence rejection, and a forged large granule beyond the verified endpoint.
- Two new adapter tests cover boundary decisions, returned-frame PCM, and conservative missing-granule/EOS-only behavior. All ten normal adapter recovery tests pass.
- **589 valid files and 9,012 seek windows remain byte identical to libvorbis:** 60 bundled files / 1,074 windows, 528 pinned upstream files / 7,920 windows, and one historical floor0 file / 18 windows.
- **All 61 duration, snap, and seek timing records match** a fresh baseline run and the established valid-file records, including the legacy missing-granule fixture.
- The 52 historical sequential-damage reports are unchanged. The prior 848-request damaged-seek PCM matrix and 66-case sequential recovery matrix were not rerun for this snapping-only change; their previous results are not counted as fresh validation here.
- Formatting, independent source review, and diff whitespace checks pass.

The pinned reference revisions remain Vorbis `0657aee69dec8508a0011f47f3b69d7538e9d262` and Ogg `be05b13e98b048f0b5a0f5fa8ce514d56db5f822`. This change uses the existing `pcm`, `oggpcm16`, `oggpcm16recover`, and `oggseek16recover` oracle modes and adds no oracle code.

The older metadata reports each contain 56 duration rows and 376 seek rows. Their differences are accounted for as follows:

| Comparison with f5095e4c5 | Direct seek mode | Snapped seek mode |
|---|---:|---:|
| Changed rows | 200 | 200 |
| Changed snap decisions | 200 | 200 |
| Changed packet size or cursor | 0 | 200 |
| Packet changes without a snap change | 0 | 0 |
| Changed clean-case rows or duration values | 0 | 0 |
| New preview or packet errors | 0 | 0 |

In direct mode, only the separately reported snap choice changes. In snapped mode, the changed target also changes the following packet's metadata. The updated reports differ from the older archived adapter on 245 direct rows and 229 snapped rows. Those are metadata diagnostics, not counts of PCM failures; the archived adapter is not used as the expected boundary oracle for the 136-request matrix.

The valid-file performance guard uses the same release harness, Windows host, and affinity mask `0x10` for both builds. Builds and decoder correctness runs finished before timing. Each process warms the operation and reports medians of 15 duration operations, 15 opens, seven preview operations, and three full decodes. Preview includes snapping, opening, seeking, and decoding initial preview audio. The initial four-file screen uses three process medians per version in alternating order.

| File | Baseline decode | Updated decode | Decode change | Baseline preview | Updated preview | Preview change |
|---|---:|---:|---:|---:|---:|---:|
| Credits | 100.9549 ms | 98.8831 ms | −2.05% | 2.4055 ms | 2.4045 ms | −0.04% |
| SRPG10 | 242.3519 ms | 233.3573 ms | −3.71% | 4.9934 ms | 4.7378 ms | −5.12% |
| Company | 7.7260 ms | 7.5993 ms | −1.64% | 1.4488 ms | 1.5032 ms | +3.75% |
| Boom | 1.3353 ms | 1.3891 ms | +4.03% | 1.4539 ms | 1.4658 ms | +0.82% |

Opening Credits increased by 55.70 µs (+4.82%) in that screen, and opening Company increased by 46.00 µs (+5.05%). One focused recheck for each used three ABBA groups, giving six process medians per version:

| File and operation | Baseline | Updated | Change |
|---|---:|---:|---:|
| Credits duration | 0.40520 ms | 0.41840 ms | +3.26% / +13.20 µs |
| Credits open | 1.17150 ms | 1.18925 ms | +1.52% / +17.75 µs |
| Credits preview | 2.43400 ms | 2.33335 ms | −4.14% / −100.65 µs |
| Credits full decode | 99.85620 ms | 99.09080 ms | −0.77% / −0.76540 ms |
| Company duration | 0.27250 ms | 0.28730 ms | +5.43% / +14.80 µs |
| Company open | 0.96120 ms | 0.97175 ms | +1.10% / +10.55 µs |
| Company preview | 1.55275 ms | 1.48690 ms | −4.24% / −65.85 µs |
| Company full decode | 7.65180 ms | 7.59260 ms | −0.77% / −0.05920 ms |

These are mixed timings, with small observed startup and duration costs. The rechecks reduce the initial opening differences and reverse Company's preview regression; they do not establish zero cost. Boom's 53.8 µs decode increase remains an unrepeated screen observation. Additional recovery work is limited to damaged intervals, but the rebuilt binary also changes code layout. The cause of the valid-file timing variation is unresolved. This correctness patch is not established as a throughput optimization or a new comparison with FFmpeg. Both the initial screen and the rechecks are retained.

The tracked regression tests can be run from the repository root:

```powershell
cargo test --offline -p deadlib-audio-decode-vorbis --test preview
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery
cargo test --offline -p deadlib-audio --test playback
cargo test --offline -p deadlib-audio-decode-vorbis -p deadlib-audio-decode -p deadlib-audio -p deadsync-audio-stream
$env:DEADLIB_LIBVORBIS_ORACLE = (Resolve-Path target/deadlib-audio-reference/vorbis-oracle-build/Release/deadlib_vorbis_oracle.exe).Path
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery recovery_pcm16_matches_pinned_libvorbis -- --ignored --nocapture
```

The local extended run used these commands, with the helper sources embedded in the JSON:

```powershell
cargo build --offline --release --manifest-path target/audio-decoder-ab/vorbis-linear-open/worktree-verified/Cargo.toml --bins
python target/audio-decoder-ab/preview-20261201/check-preview.py before
python target/audio-decoder-ab/preview-20261201/check-preview.py after
python target/audio-decoder-ab/preview-20261201/check-existing-damage.py
python target/audio-decoder-ab/preview-20261201/summarize-preview.py
python target/audio-decoder-ab/preview-20261201/check-timing.py target/audio-decoder-ab/preview-20261201/baseline/codec-timing-audit.exe before
python target/audio-decoder-ab/preview-20261201/check-timing.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/codec-timing-audit.exe after
python target/audio-decoder-ab/vorbis-linear-open/check-pcm.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/vorbis-linear-parity.exe target/audio-decoder-ab/preview-20261201/bundled-pcm.tsv
python target/audio-decoder-ab/vorbis-linear-open/check-upstream-pcm.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/vorbis-linear-parity.exe target/audio-decoder-ab/preview-20261201/upstream-pcm.tsv target/deadlib-audio-reference/corpus/upstream-a03aae8d2a314f41aea1e7eed800bf97
python target/audio-decoder-ab/vorbis-linear-open/check-upstream-pcm.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/vorbis-linear-parity.exe target/audio-decoder-ab/preview-20261201/floor0-pcm.tsv target/deadlib-audio-reference/corpus/floor0
python target/audio-decoder-ab/preview-20261201/bench-valid.py
python target/audio-decoder-ab/preview-20261201/bench-valid.py credits
python target/audio-decoder-ab/preview-20261201/bench-valid.py company
```

Baseline release executables were copied before changing the implementation and verified against the candidate hashes in the preceding committed report. For a fresh reproduction, build the private harness separately against f5095e4c5 and this follow-up, update its absolute Cargo dependency path, and retain each binary before rebuilding. The saved-binary hash assertion identifies this run's baseline; freshly rebuilt binaries need their own verified source and binary identity because build paths or toolchains can change executable hashes. Historical metadata comparison scripts also require the older archived adapter already used by the preceding report. The JSON preserves their input baseline TSVs and this run's output TSVs. The field `practice_frame_from_returned_snap` in the boundary matrix records only the f32/floor conversion; the 250 ms acceptance rule is exercised by the worker test, not by that field.

Remaining work includes the ambiguous EOS-only PCM recovery policy, broader malformed/chained/multiplexed layouts, remaining FFmpeg performance gaps and observed startup variation, and physical device-clock validation. The existing worker bypass for Ogg cuts below one second is unchanged. Software worker/render tests verify sample selection and timing maps; they do not measure driver buffering, jitter, audible latency, or device-clock drift.
