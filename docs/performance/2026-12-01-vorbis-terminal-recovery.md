# Native Vorbis terminal seeks and empty playback replacements, 2026-12-01

Vorbis seeks now distinguish a recoverable final source clock from an ambiguous tail after Ogg page loss. A known nil EOS page can anchor surviving overlap even when intermediate completed-page granules are missing. When an audio-bearing EOS is the only remaining anchor and its final trimming leaves the source clock uncertain, the seek deliberately advances to the known emitted end and returns EOF. The playback worker validates the audible cut as well as its eight-frame pre-roll. Completing an empty replacement also retires queued audio from the old generation.

The baseline is `ac719f765696621e16c80501330bc11dbf5eceee` (`fix(audio): reanchor damaged Vorbis packet snapping`). Fresh paired checks cover 24 mutated files and 400 ordered requests. All 376 assigned expectations pass, including 256 that the baseline failed. The remaining 24 requests begin in healthy audio and cross a loss; their PCM and metadata remain unchanged, but they are not assigned an exact source-clock expectation.

[The results JSON](2026-12-01-vorbis-terminal-recovery-results.json) preserves every terminal request before and after the change, the wider damaged-seek matrix, source and binary hashes, test records, performance samples, historical metadata reports, and private reproduction sources. Measurements use the same Windows host. The report date uses Europe/Paris.

An EOS granule can include final packet trimming. After losing a page, the missing duration and that trim are separate unknowns. Counting the surviving packets backward from the final granule does not generally identify their original starting position. The new native regression constructs two intact streams with different packet layouts inside the subsequently deleted page and different final trims. Both are accepted and decoded by the native strict decoder. Deleting that page produces identical damaged bytes, yet the intact surviving tails have different source clocks. The test verifies nonzero PCM and the common aligned suffix. This is a concrete ambiguity witness using native fixture construction, not a new independent C-oracle proof.

The chosen behavior is therefore conservative. EOF after an ambiguous terminal seek means that the decoder declined to assign a timestamp to the tail. It does not mean that no physical audio packets survive. Fresh sequential decoding keeps its existing recovery policy, including its counted timeline through damage. Likewise, a cut that starts in known healthy audio and only later crosses a hole retains that sequential behavior. This patch validates the requested cut; it does not establish exact source timing for all later damaged playback.

A known nil EOS has no completed packet and adds no final-packet trim under the decoder's existing validation policy. Its verified endpoint can locate the surviving overlap. The implementation finishes packet capture and checks the end granule before using this anchor. Completed empty or non-audio packets do not qualify as nil EOS. If no usable surviving overlap remains, the seek ends without PCM.

For example, after the penultimate Credits page is removed, an ordinary seek to frame 2,860,225 previously returned audio using an unverified counted clock. It now publishes the known emitted end, frame 2,892,139, and returns EOF. In the separate Credits fixture with a known nil EOS and unknown survivor granules, a request inside the earlier hole instead advances to the independently established first clean frame, 304,832, and returns PCM identical to the intact source.

The new `try_seek_with_preroll(target, preroll)` entry point starts at `target.saturating_sub(preroll)` while resolving transport loss through the audible target. The decoder adapter exposes the same distinction and the worker passes its existing eight-frame pre-roll. Without this distinction, a cut one or seven frames after a gap boundary could seek just before the gap, pass the healthy-start check, and then play the uncertain tail. Healthy streams retain their earlier pre-roll position. Recovered starts can provide fewer pre-roll frames, and the adapter publishes the actual start before the worker computes trimming. A recovered anchor is retained until the audible cut is checked; a subsequent hole invalidates it.

Repeated terminal seeks and later seeks back into healthy audio are covered. A separate regression verifies that a seek with pre-roll at a recovered endpoint succeeds when the page limit equals the fixture's page count; opening is rejected when the limit is one page smaller. The loop now recognizes the physical end after the last allowed returned page without needing an extra iteration solely to observe EOF. `PageReader.position()` tracks the logical end of that returned page, so read-ahead does not skip buffered pages.

The empty replacement defect was reproduced before changing production code. An already-open renderer held active and queued old-generation samples with value 12,000. After a replacement completed without producing PCM, the next callback returned 32 old samples instead of 32 zeros. Completion previously required at least one newly published frame before announcing generation readiness. Removing that requirement lets the renderer retire the old generation even when its replacement is empty; ownership and cancellation checks remain.

The live worker regression now verifies two silent callbacks, absent stale timing, recycled old blocks, and successful playback of a subsequent ordinary generation with different PCM and timestamps. It covers an empty looping WAVE cut beyond EOF and terminal Vorbis cuts at one, seven, eight, and nine frames after the gap boundary. The Vorbis cases use a finite nonlooping cut so a regression cannot hang the test. These are software renderer tests and use no physical audio device.

The terminal matrix uses four bundled assets, both CRC corruption and page deletion, and three layouts:

| Layout | Requests | Assigned expectations | Baseline failures | Updated failures |
|---|---:|---:|---:|---:|
| Audio-bearing EOS is the only anchor after loss | 144 | 136 | 96 | 0 |
| Known nil EOS with unknown survivor granules | 144 | 136 | 96 | 0 |
| Known nil EOS with no surviving tail overlap | 112 | 104 | 64 | 0 |
| Total | 400 | 376 | 256 | 0 |

The 376 assigned expectations comprise 72 clean controls, 48 at-or-past-end requests, 96 nil-anchor PCM windows, and 160 terminal clamps. The clamps assert the chosen policy: 96 decline ambiguous audio-EOS tails and 64 handle the absent overlap before nil EOS. They are not 160 libvorbis PCM-recovery successes. All 120 previously passing assigned requests retain the same PCM and metadata. Reverse and repeated requests exercise state reset within each reader.

For the nil-anchor cases, the intact libvorbis decoder independently supplies the expected PCM. The intact packet-seek oracle supplies survivor packet endpoints, including the continued-packet skip needed by Training. The synthesized intact nil-EOS controls are also decoded by libvorbis and match the original source prefix exactly. The candidate's complete 1,024-frame windows, or the shorter available tail, match those expectations at the expected source position. The private terminal harness uses ordinary seeks with zero pre-roll; native, adapter, and worker regressions separately exercise eight-frame pre-roll.

Validation completed successfully:

- **283 normal tests passed, zero failed**, across `deadlib-audio-decode-vorbis`, `deadlib-audio-decode`, `deadlib-audio`, and `deadsync-audio-stream`, with no compiler warnings. Six native EOS tests and two adapter tests are new; the existing playback integration test is extended.
- The existing pinned-libvorbis external-oracle test passed separately. The normal suite reports 90 ignored tests; one is that separately executed test, leaving 89 existing manual/external tests unexecuted.
- **589 valid files and 9,012 seek windows remain byte identical to libvorbis:** 60 bundled files / 1,074 windows, 528 pinned upstream files / 7,920 windows, and one historical floor0 file / 18 windows.
- **All 61 duration, snap, and seek timing records match** both a fresh baseline run and the established records, including the legacy missing-granule fixture.
- All 24 terminal fixtures retain exactly the same fresh sequential PCM hashes, dimensions, duration, status, and final cursor as the saved baseline binary. The 52 historical sequential-damage metadata reports are also unchanged. The older 66-case sequential recovery matrix was not rerun.
- The wider damaged-seek run freshly checks 64 cases and 848 ordered requests. All **788 assigned expectations pass**: 28 clean windows, 258 forward clamps, 470 surviving windows, and 32 newly specified terminal clamps. The 756 previously assigned records and 60 crossing-loss records retain their prior PCM and metadata. This comparison uses the saved `seek-20261130` results; the complete 848-request baseline was not rerun.
- All **136 packet-snap decisions remain unchanged** and satisfy their expected policy. Eight diagnostic direct-packet outcomes in that matrix now return EOF under the terminal policy. These probes are boundary checks, not independent post-snap PCM comparisons for every request.
- Formatting, independent source review, and diff whitespace checks pass.

The older direct and snapped metadata reports each contain 56 duration rows and 376 seek rows. Changes relative to the preceding committed report are fully accounted for:

| Comparison with ac719f765 | Direct mode | Snapped mode |
|---|---:|---:|
| Changed packet outcomes | 16 | 16 |
| Changed snap decisions | 0 | 0 |
| Changed duration or clean rows | 0 | 0 |
| New preview or packet errors | 0 | 0 |
| Differences from the older archived adapter | 245 | 229 |

The changed rows are four assets times two damage types times targets at the lower gap boundary and one frame after it. Each retains `Ok(None)` for snapping and changes a returned packet to successful EOF. These reports do not print the cursor at EOF; immediate endpoint publication is established by the native and adapter tests and the terminal window harness. The archived-adapter differences are historical metadata diagnostics, not counts of current PCM failures.

The pinned reference revisions remain Vorbis `0657aee69dec8508a0011f47f3b69d7538e9d262` and Ogg `be05b13e98b048f0b5a0f5fa8ce514d56db5f822`. Existing `pcm`, `oggpcm16`, `oggpcm16recover`, and `oggseek16recover` modes are reused without new oracle code. The production change adds no DSP arithmetic, dependency, unsafe code, or CPU requirement.

The performance guard compares the saved ac719f765 binaries with the final candidate release build on the same host and affinity mask `0x10`. Builds and correctness runs completed before timing. Each process warms the operation and reports medians of 15 duration operations, 15 opens, seven preview operations, and three full decodes. The initial screen uses three process medians per version in the order baseline, candidate, candidate, baseline, baseline, candidate.

| File | Baseline decode | Updated decode | Decode change | Baseline preview | Updated preview | Preview change |
|---|---:|---:|---:|---:|---:|---:|
| Credits | 102.4317 ms | 101.9785 ms | -0.44% | 2.3347 ms | 2.7057 ms | +15.89% |
| SRPG10 | 245.3664 ms | 250.2222 ms | +1.98% | 5.0968 ms | 5.2920 ms | +3.83% |
| Company | 7.9499 ms | 8.7765 ms | +10.40% | 1.5216 ms | 1.6261 ms | +6.87% |
| Boom | 1.3459 ms | 1.3626 ms | +1.24% | 1.5055 ms | 1.6240 ms | +7.87% |

The largest screen increases prompted one focused recheck each for Credits and Company. Each recheck uses three ABBA groups, providing six process medians per version:

| File and operation | Baseline | Updated | Change |
|---|---:|---:|---:|
| Credits duration | 0.39795 ms | 0.42300 ms | +6.29% / +25.05 us |
| Credits open | 1.25115 ms | 1.24360 ms | -0.60% / -7.55 us |
| Credits preview | 2.44300 ms | 2.46285 ms | +0.81% / +19.85 us |
| Credits full decode | 100.58000 ms | 99.98435 ms | -0.59% / -0.59565 ms |
| Company duration | 0.29240 ms | 0.30520 ms | +4.38% / +12.80 us |
| Company open | 0.96415 ms | 1.02530 ms | +6.34% / +61.15 us |
| Company preview | 1.61230 ms | 1.63785 ms | +1.58% / +25.55 us |
| Company full decode | 8.21390 ms | 8.15040 ms | -0.77% / -0.06350 ms |

The repeats reduce the large initial Credits preview increase and reverse Company's decode increase. Duration and startup costs remain in the measurements, especially Company's opening time. SRPG10 and Boom have only the initial screen; their increases remain unrepeated observations. The cause of the valid-file timing variation is unresolved. Both screen and repeat samples are preserved. This correctness patch does not establish zero cost, a throughput improvement, or a new result against FFmpeg.

The benchmark's preview operation snaps, opens, seeks with `round()`, and decodes at least 4,096 frames. It does not run the practice wrapper's 250 ms acceptance cap, its `f32`/floor conversion, the worker's eight-frame pre-roll, or a physical renderer. Those software playback rules are covered by the worker regressions. The existing worker seek bypass for Ogg cuts below one second is unchanged.

Tracked regressions can be reproduced from the repository root:

```powershell
cargo test --offline -p deadlib-audio-decode-vorbis --test seek_eos
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery
cargo test --offline -p deadlib-audio --test playback
cargo test --offline -p deadlib-audio-decode-vorbis -p deadlib-audio-decode -p deadlib-audio -p deadsync-audio-stream
$env:DEADLIB_LIBVORBIS_ORACLE = (Resolve-Path target/deadlib-audio-reference/vorbis-oracle-build/Release/deadlib_vorbis_oracle.exe).Path
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery recovery_pcm16_matches_pinned_libvorbis -- --ignored --nocapture
```

The local extended run used these commands. The private helper and harness sources are embedded in the JSON:

```powershell
python target/audio-decoder-ab/eos-20261201/check-eos.py before
python target/audio-decoder-ab/eos-20261201/check-sequential.py before
python target/audio-decoder-ab/eos-20261201/check-timing.py target/audio-decoder-ab/eos-20261201/baseline/codec-timing-audit.exe before
cargo build --offline --release --manifest-path target/audio-decoder-ab/vorbis-linear-open/worktree-verified/Cargo.toml --bins
python target/audio-decoder-ab/eos-20261201/check-eos.py after
python target/audio-decoder-ab/eos-20261201/check-sequential.py after
python target/audio-decoder-ab/eos-20261201/check-seek-windows.py
python target/audio-decoder-ab/eos-20261201/check-preview.py after
python target/audio-decoder-ab/eos-20261201/check-existing-damage.py
python target/audio-decoder-ab/eos-20261201/check-timing.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/codec-timing-audit.exe after
python target/audio-decoder-ab/vorbis-linear-open/check-pcm.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/vorbis-linear-parity.exe target/audio-decoder-ab/eos-20261201/bundled-pcm.tsv
python target/audio-decoder-ab/vorbis-linear-open/check-upstream-pcm.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/vorbis-linear-parity.exe target/audio-decoder-ab/eos-20261201/upstream-pcm.tsv target/deadlib-audio-reference/corpus/upstream-a03aae8d2a314f41aea1e7eed800bf97
python target/audio-decoder-ab/vorbis-linear-open/check-upstream-pcm.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/vorbis-linear-parity.exe target/audio-decoder-ab/eos-20261201/floor0-pcm.tsv target/deadlib-audio-reference/corpus/floor0
python target/audio-decoder-ab/eos-20261201/bench-valid.py
python target/audio-decoder-ab/eos-20261201/bench-valid.py credits
python target/audio-decoder-ab/eos-20261201/bench-valid.py company
python target/audio-decoder-ab/eos-20261201/analyze-results.py
python target/audio-decoder-ab/eos-20261201/package-results.py
```

The seven baseline executables were copied before changing production code and match the candidate hashes in the preceding committed report. For a fresh reproduction, build the private harness separately against ac719f765 and this follow-up, update its absolute Cargo dependency path, and retain each binary before rebuilding. Fresh builds need their own verified source and binary identity because build paths or toolchains can change executable hashes. The historical comparison scripts also need the saved prior matrix/TSVs and archived adapter; their locations and hashes or full text are preserved here and in the preceding reports. Run `check-eos.py` and `check-sequential.py` sequentially because the former rewrites their shared fixtures.

Remaining work includes broader malformed, chained, and multiplexed layouts; the source-clock policy for playback that crosses loss after a healthy cut; remaining FFmpeg performance gaps and observed startup variation; and physical device-clock validation. A live rate or pitch change exactly at EOF may still need a separate generation handoff when no new block reaches the existing generation update. This patch fixes empty replacement completion but does not claim that broader transition case. Software tests establish sample selection and timing-map behavior; driver buffering, jitter, audible latency, and clock drift remain unmeasured.
