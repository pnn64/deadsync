This pass reduces Vorbis decode time and fixes two terminal playback behaviors on top of `e5614689fa4cb2e6511fb9a6650647ea2d077ab1` (`feat(audio): use native decoders for playback`). In repeated Windows comparisons, credits fell from **105.60 to 96.24 ms** and SRPG10 from **258.85 to 237.68 ms**. Exact PCM and seek validation still passes for **589 files and 9,012 seek windows**. Measurements were taken from the candidate working tree before committing.

The primary objective was full-file decode throughput through the native application adapter. Duration lookup, opening, preview startup, exact output, error behavior and allocation behavior were checked separately, following [rust-maximum-performance.md](../../rust-maximum-performance.md). This is a measured throughput improvement with some small per-file costs, not a claim that every operation or file became faster.

Three targeted comparison rounds produced the following medians. Each round interleaved the frozen native baseline, candidate, FFmpeg, FFmpeg, candidate and baseline on the same CPU.

| File | Committed native | Candidate native | Native elapsed change | FFmpeg 9.1 |
| --- | ---: | ---: | ---: | ---: |
| credits.ogg | 105.605 ms | 96.243 ms | -8.86% | 107.294 ms |
| SRPG10 (loop).ogg | 258.855 ms | 237.678 ms | -8.18% | 237.551 ms |
| SRPG9 (loop).ogg | 225.541 ms | 214.521 ms | -4.89% | 202.237 ms |
| Shooting Star - faux VRC6 remix (loop).ogg | 149.531 ms | 136.648 ms | -8.62% | 135.822 ms |
| Xuxa fami VRC6 (loop).ogg | 118.595 ms | 120.354 ms | +1.48% | 109.293 ms |
| media/stepmania-395/company.ogg | 7.557 ms | 7.650 ms | +1.23% | 6.573 ms |

Credits takes 10.30% less elapsed time than FFmpeg in this comparison. SRPG10's native/FFmpeg difference is only 0.126 ms (0.053%); that supports an effective tie here, not a decisive win. Shooting Star also has a small FFmpeg advantage. SRPG9, Xuxa and company remain material external-comparator gaps. FFmpeg is the performance reference from the previous work; no universal fastest-decoder claim is made.

The separate 60-file corpus screen used one comparison round, giving two process medians per implementation and file. Native full-file decode medians decreased on 43 files. The sum of one median per file fell from 2,565.936 to 2,387.292 ms, a 6.96% reduction. This sum gives every file one decode; it is not a measured gameplay workload distribution. The unweighted geometric mean elapsed ratio improved by 3.06%.

Against FFmpeg, that screen recorded 33 native wins and 12 FFmpeg wins among 45 files with matching sample rate, channel count and frame count. Another 15 files had differing output dimensions and were excluded from that ranking. Matching dimensions does not establish identical FFmpeg/native PCM. The small SRPG10 and Shooting Star screen leads did not survive the longer targeted comparison; both reports are retained rather than replacing one with the more favorable result.

| Corpus metric, sum of 60 per-file medians | Committed native | Candidate native | Elapsed change |
| --- | ---: | ---: | ---: |
| Duration lookup | 21.048 ms | 21.139 ms | +0.43% |
| Opening | 73.823 ms | 74.172 ms | +0.47% |
| Preview startup | 128.575 ms | 128.690 ms | +0.09% |
| Full-file packet decode | 2,565.936 ms | 2,387.292 ms | -6.96% |

Opening and preview costs must not be described as universal improvements over this committed baseline. In the targeted repeats, Xuxa opening rose from 1.591 to 1.713 ms (+7.64%) and preview startup from 3.135 to 3.220 ms (+2.71%). Nine additional native A/B cases rechecked the largest first-screen startup/UI outliers. Most large short-file regressions did not repeat; previous-row retained a 0.0248 ms full-decode increase, and vrtuous faults retained a 0.0499 ms opening increase. All per-process samples and all four metrics are in the results file. These costs are retained explicitly alongside the larger throughput gains.

The optimization was guided by the common residue path. The prior SRPG10 instrumentation attributed about 47% of decode time to residue. Across four instrumented decodes, 98.94% of 42,552,632 Huffman calls hit a primary leaf; that count includes floor and classification users as well as residue. The old dimension histogram divided dimensions by two, so its printed DIM2 bucket cannot be treated as an exact dimension-two count.

Source comparison covered FFmpeg's [Vorbis residue decoder](https://www.ffmpeg.org/doxygen/trunk/vorbisdec_8c_source.html), [bit/VLC reader](https://ffmpeg.org/doxygen/trunk/get__bits_8h_source.html), and [VLC table construction](https://ffmpeg.org/doxygen/trunk/vlc_8c_source.html), plus the pinned local libvorbis `lib/codebook.c`. FFmpeg uses preexpanded vectors, bounded VLC tables and specialized residue loops. The native implementation already had preexpanded vectors and primary tables, so the useful change was reducing repeated state traffic in the frequent primary-hit path. The reviewed FFmpeg source is trunk; the installed 9.1 binary's exact source revision is unavailable.

The retained production changes are:

- [codebook.rs](../../crates/deadlib-audio/decode/vorbis/src/codebook.rs) and [residue.rs](../../crates/deadlib-audio/decode/vorbis/src/residue.rs) establish a private view of a validated complete prefix table and that book's existing DIM2 vectors once per partition. A local bit-cache loop processes successive primary leaves, adds each vector immediately in the original order, and publishes reader state before a refill, long-code continuation or packet-tail fallback. The original generic decoder handles those fallbacks. Checked indexing remains; the change adds no unsafe code, heap allocation, dependency or CPU requirement.
- [bitpack.rs](../../crates/deadlib-audio/decode/vorbis/src/bitpack.rs) omits a redundant mask from an already bounded eight-byte refill. High uncredited bits are lookahead into the same immutable input; future refill ORs the identical bits. The credited available-bit count still controls all consumption and logical EOF. The emitted refill removes two variable shifts.
- [stream.rs](../../crates/deadlib-audio/src/stream.rs) completes readiness publication for valid queued PCM when decoding exits with an error, while returning that original error. Existing cancellation and generation checks still apply. It also terminates looping segments that emit no frames, preventing repeated reopen work for zero-length cuts and starts beyond EOF. Both defects predate the native-decoder integration commit.

Candidate selection was bounded. The refill-only experiment was small and mixed; the first safe prefix view improved the main tracks; the local-cache version then reduced credits and SRPG10 time by another 6.32% and 7.89% respectively in its initial comparison against that view. These percentages are from different experiments and must not be multiplied. A prior fused two-symbol table experiment was recovered with regressions on credits, ranking and company, so it was not repeated or retained.

Generated assembly confirms that the cached DIM2 loop updates cache/available in registers and publishes both reader fields once on burst exit, before refill or continuation. The baseline stores both fields on each primary leaf. Both root-table and vector bounds checks remain in the optimized loop. The impossible MISSING-table-entry comparison is absent from that loop and remains in the generic fallback.

Fresh pinned ABBA stage profiles verify the intended mechanism. These profiles average ten instrumented decodes per process, using the raw Vorbis reader and float output; they are attribution evidence, not the application PCM16 timing table above. Transform substage counters overlap the floor-gain/IMDCT category and must not be summed with it.

| Instrumented residue stage | Committed code | Candidate code | Elapsed change |
| --- | ---: | ---: | ---: |
| credits | 53.625 ms | 45.775 ms | -14.64% |
| SRPG10 | 121.100 ms | 102.360 ms | -15.47% |
| Xuxa | 42.225 ms | 39.005 ms | -7.63% |

Xuxa received an additional diagnostic pass because its full-file comparison regressed. Its 99,832 accelerated DIM2 calls all used 16- or 32-sample partitions, the same sizes as credits and SRPG10. It decoded 91.89% of these vectors from the cached loop, versus 89.87% and 89.59% for those two winning cases; none of its calls did zero cached work. Company made no calls to this DIM2 stereo path. These observations do not support a short-partition threshold or a special case. The end-to-end Xuxa regression remains unexplained; code layout or work outside this kernel are hypotheses, not established causes.

Validation completed on the final source:

- `cargo test --offline -p deadlib-audio-decode-vorbis -p deadlib-audio-decode -p deadlib-audio`: 235 passed, zero failed, 89 existing manual/external-oracle tests ignored. No golden regeneration was run.
- Exact libvorbis PCM and seek comparisons: 60 bundled files / 1,074 windows; 528 upstream files / 7,920 windows; one historical floor0 file / 18 windows. Total: 589 files / 9,012 windows. Linear output, application cursor positioning, seek windows and the harness's parallel-load checks pass. The reports retain the previous dimensions and seek counts.
- All 61 duration/snap/seek timing rows match the previous report exactly, including `duration-legacy-boom.ogg` with its missing granules.
- New tests compare the actual cached vector-add path with the generic decoder and unaccelerated tree across sparse/deep codebooks, offsets, short tails, 32-bit continuations, and late failure after 65/129 short symbols. Stereo residue matches the planar path on partial vectors and truncated packets in both behavior/layout modes. The mixed-width bitreader test checks independent expected bits and sticky EOF. Existing packet/reset/in-page mapping allocation checks pass.
- Playback tests confirm that an advertised 8,192-frame WAV truncated after 4,096 valid frames still returns `UnexpectedEof`, plays its queued prefix, emits silence afterward and retains contiguous generation-tagged timing. Zero-length and past-EOF loops finish without cancellation.
- All 52 damaged-page sequential results and both 432-row damaged-seek reports are identical to the prior reports. The existing 87 direct-seek and 11 snapped-seek differences from the archived reader remain. Sequential checks establish EOF/frame-count behavior, not byte-exact damaged-file PCM.
- Targeted formatting and `git diff --check` completed before committing the production code and reports.

The host was Windows x86_64 on an Intel Xeon E5-2696 v4, 22 cores / 44 logical processors. Timed subprocesses inherited affinity mask `0x10` (logical CPU 4). Rust was 1.100.0 (`0ef1bc386`, LLVM 23.1.5), with the existing static-CRT flag and the same release/LTO/panic-abort harness configuration for both native versions. No compiler or competing benchmark ran during the controlled comparisons. OS caches were warmed, and unrelated OS activity was not controlled.

Native full-decode process results are medians of three timed passes after warmup; FFmpeg process results are medians of six passes after warmup, with one codec thread and PCM16 conversion. The table reports medians of those process medians. A targeted three-round comparison therefore has six process summaries per implementation, not one large pooled median. The timed boundary includes opening/setup, I/O, decoding and output conversion; process launch is outside it. Close differences are observed medians, not demonstrated statistical significance. No physical-device latency, clock drift, callback-jitter, listening or gameplay-FPS claim follows from these measurements.

[Machine-readable results](2026-11-30-native-audio-results.json) preserve all comparisons, per-process stage samples, candidate trials, input/source/binary hashes, validation counts and profiles. Raw artifacts and private diagnostics are under `target/audio-decoder-ab/continuation-20261130/`. The measured candidate is `prefix-vector-cache.exe`; the rebuilt final auditor has a byte-identical 1,215,488-byte `.text` section after test cleanup and formatting (SHA-256 `e4d3f594595d4fd8e30a4819c0db092828e6b0866e64b2792382524752ea21d3`). Their `.rdata` sections differ in 43 bytes; both whole-executable hashes are recorded.

The broad integration goal remains open. Missing/truncated-final-EOS salvage, late missing granules beyond the existing 64 KiB classifier, combined legacy-granule/page-damage behavior and physical device-clock validation still need separate work. FFmpeg also retains the meaningful per-file leads shown above. The new terminal playback fixes do not change Ogg container acceptance policy.

Reproduction commands from the repository root, using the retained frozen baseline and harnesses:

```powershell
cargo test --offline -p deadlib-audio-decode-vorbis -p deadlib-audio-decode -p deadlib-audio
cargo build --release --offline --manifest-path target/audio-decoder-ab/vorbis-linear-open/worktree-verified/Cargo.toml --bins

$audioV = 'target/audio-decoder-ab/vorbis-linear-open'
$audioC = 'target/audio-decoder-ab/continuation-20261130'
$audioRunner = "$audioV/worktree-verified/target/release/vorbis-linear-parity.exe"
$audioGrid = (Get-Content -LiteralPath "$audioV/exact-dsp-upstream-grid-path.txt" -Raw).Trim()
python "$audioV/check-pcm.py" $audioRunner "$audioC/recheck-bundled-parity.tsv"
python "$audioV/check-upstream-pcm.py" $audioRunner "$audioC/recheck-upstream-parity.tsv" $audioGrid
python "$audioV/check-upstream-pcm.py" $audioRunner "$audioC/recheck-floor0.tsv" 'target/deadlib-audio-reference/corpus/floor0'

python "$audioC/paired-ffmpeg.py" --candidate "$audioC/prefix-vector-cache.exe" --label recheck-corpus --rounds 1 --full
python "$audioC/paired-ffmpeg.py" --candidate "$audioC/prefix-vector-cache.exe" --label recheck-targeted --rounds 3
```
