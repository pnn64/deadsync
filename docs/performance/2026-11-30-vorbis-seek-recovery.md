# Native Vorbis seeks after page loss, 2026-11-30

Native Vorbis seeks now restore the source clock before trimming audio from the first surviving page after a missing or checksum-damaged page. A seek into unavailable audio advances to the first overlap supported by complete surviving packets, and the adapter publishes that effective frame before the playback worker calculates preroll and timestamps.

The baseline is `2fc25d215d79f646c0b66310b99d5cc01abca2b1` (`fix(audio): recover truncated and damaged Vorbis streams`). Measurements and checks were collected from the follow-up working tree before its commit. [The results JSON](2026-11-30-vorbis-seek-recovery-results.json) contains individual requests, PCM hashes, reference statuses and clocks, source and binary hashes, test logs, timings, and reproduction helper sources.

## The reproduced defect

The old reader could decode the first surviving page using the preceding page's provisional clock, discard samples while trying to reach the requested frame, and restore the correct clock only at the surviving page's end. This could skip healthy audio while still reporting the requested position.

Fresh baseline probes found the same concrete error in four assets. Each request below asks for the last frame of the first surviving page, followed by a 1,024-frame window. The committed baseline returns exactly the intact window starting one frame later. The corrected output matches both the intact PCM and the seekable libvorbis reference at the requested frame.

| Asset | Lost CRC page | Requested frame | Baseline window actually starts at | Corrected start |
|---|---:|---:|---:|---:|
| Credits | 64 | 308,479 | 308,480 | 308,479 |
| SRPG10 | 17 | 819,775 | 819,776 | 819,775 |
| Ranking | 47 | 222,527 | 222,528 | 222,527 |
| Training | 8 | 105,215 | 105,216 | 105,215 |

The expected windows contain nonzero audio. The comparison uses full PCM bytes, rather than packet length or cursor reports alone. Broader regressions also exercise targets earlier in the surviving page, where the old trimming order could skip substantially more audio.

## Recovery and playback contract

For an ordinary sparse seek, the reader retains the next verified page in its existing buffer. The first read consumes that same page; it does not read or decode the page twice.

After transport loss, the seek path inspects packet modes until it reaches a known non-EOS granule. It selects the first complete surviving audio packet as clean pre-roll and counts the subsequent overlap spans. Subtracting those spans from the verified endpoint locates the first independently decodable frame. The decoder is then primed at that clock before any requested-frame trimming occurs.

Unknown-granule pages remain part of the overlap count. A second transport hole resets the candidate because the duration of another missing span cannot be inferred. A leading continued packet whose beginning was lost is skipped. The probe retains the pre-hole sequential clock as a lower bound and rejects contradictory backward timing. Page and packet limits, CRC verification, and the verified physical endpoint continue to bound recovery.

The new `OggLinearReader::position()` exposes the effective position immediately after a successful seek. The application adapter uses it to publish a forward clamp. This matters because the playback worker reads `current_frame()` before requesting PCM: updating the cursor after the first packet would leave its preroll and source-time mapping wrong.

The worker's existing contract already handles this result. It starts recovered samples immediately, calculates zero additional preroll when the decoder has moved beyond the requested start, and maps the first output sample to the actual recovered source time. `Cut.length_sec` remains an output duration. The requested cut therefore retains its output-frame budget while its source origin moves forward. Recovery inserts no silence for the missing span.

Sequential recovery retains its previous overlap and emitted-frame behavior. Uninterrupted streams with missing granules retain counted timing, including the existing all-unknown/nil-EOS case. No DSP arithmetic, dependency, CPU requirement, or Rust `unsafe` code was added.

## Ordered damaged-file PCM checks

The new matrix covers 64 cases and 848 ordered seek requests on four bundled assets. It includes clean controls, checksum failures, single and double page deletion, and eight combinations with an unknown timestamp on the first surviving page. Each native process reuses one reader across requests, including reverse and repeated seeks. Requested PCM windows contain up to 1,024 frames.

The first recoverable frame is derived independently from intact reference packet endpoints. When a survivor begins with a continued packet, that unavailable packet is skipped before selecting pre-roll. Expected samples come from the intact file's pinned libvorbis PCM16 output.

| Request category | Requests | Result |
|---|---:|---|
| Clean controls | 28 | Exact PCM and immediate cursor at the requested frame |
| Healthy audio after the loss | 470 | Exact PCM and immediate cursor at the requested frame |
| Requested position inside unavailable audio | 258 | Exact PCM and immediate cursor at the first independently decodable frame |
| Window starts before a loss and crosses it | 60 | All match damaged seekable libvorbis PCM; not assigned an intact-window expectation |
| Only an EOS anchor remains after the loss | 32 | Recorded separately: 24 match damaged seekable libvorbis PCM and eight differ |

All **756 requests with a defined clean PCM-and-clock expectation pass**. The other 92 requests are not counted as clean-window passes. The matrix has no native seek or read errors; 832 requests fill the window and 16 reach EOF. All 64 duration values, sample rates, and frame hints match the seekable reference metadata.

The damaged seekable reference is diagnostic, not a universal definition of the first recoverable position. It differs from the intact expected window in 260 of the 470 healthy requests and in all 258 forward-clamp requests. Native output matches the independently located intact PCM in those cases. Its actual seek statuses, reported positions, read blocks, and PCM hashes are retained, including cases where its reported position jumps to the end of the stream while reads still return audio.

### Reference mode

The C oracle adds `oggseek16recover`. It uses a single seekable logical stream, performs requests in order on one reader, and performs no implicit initial seek. Its binary response includes stream metadata, each `ov_pcm_seek` result and position, PCM16 blocks and their positions, the final read result, and read-phase `OV_HOLE` counts. Other read errors are recorded rather than silently treated as EOF. Holes handled internally by `ov_pcm_seek` are not included in the read-phase count.

The source revisions are Vorbis `0657aee69dec8508a0011f47f3b69d7538e9d262` and Ogg `be05b13e98b048f0b5a0f5fa8ce514d56db5f822`; both reference checkouts were clean. Existing `oggpcm16` and sequential `oggpcm16recover` modes are unchanged.

## What the old 87 / 11 differences meant

The previous harness compared duration bits, preview decisions, and the size and cursor of one packet after each seek. It did not compare PCM. Its 432 records in each mode comprise 56 duration records and 376 seek records.

| Previous difference category | Direct seeks | Snapped seeks |
|---|---:|---:|
| Cursor only | 55 | 0 |
| Packet size and cursor | 21 | 0 |
| Duration | 7 | 7 |
| Archived seek error versus native EOF | 4 | 4 |
| Total | 87 | 11 |

The archived adapter's final `seek_and_collect` call ignores `SeekOutcome::Overshoot`. That outcome leaves the previous cursor intact. In 67 direct probe records, an off-target packet start calculated from the archived cursor equals the preceding probe's cursor exactly. This is a reason to compare samples and real source positions before treating the archived counters as expected behavior.

Correct forward clamps and packet trimming intentionally change the metadata comparison:

| Metadata comparison | Direct seeks | Snapped seeks |
|---|---:|---:|
| Changed records relative to `2fc25d215` | 174 | 136 |
| Differences from the archived adapter after this fix | 176 | 147 |

There are no changed clean-case records, duration values, or preview decisions, and no new seek/read errors. The seven duration and four terminal-outcome differences remain. The increased packet/cursor difference counts reflect the changed seek behavior; they are not a count of PCM failures. The 52 older sequential damage cases remain unchanged.

## Validation

- **269 normal tests passed, zero failed**, across `deadlib-audio-decode-vorbis`, `deadlib-audio-decode`, `deadlib-audio`, and `deadsync-audio-stream`. The test run reported no compiler warnings.
- The existing seven-case external-oracle test passed separately. The normal suite lists 90 ignored tests; one is that separately executed test, leaving the 89 pre-existing manual/external tests unexecuted.
- Two new native tests cover checksum/deletion damage, missing prefix or survivor granules, source-clock trimming, immediate clamps, repeated seeks, and another hole before the first usable anchor. All 11 native recovery tests pass, including the verified-endpoint fence.
- Two new adapter tests cover four bounded real assets, both damage types, known/unknown survivor timestamps, full PCM windows, continued packets, immediate cursors, and repeated reverse seeks. All eight normal adapter recovery tests pass.
- A new case inside the existing playback test deletes Credits page 64 and seeks into the missing interval. The actual decoder worker and renderer produce the exact next 2,048 clean frames starting at output frame zero, publish the correct first source timestamp and contiguous mappings, preserve the cut's output length, and render silence afterward. The test uses no audio device or wall-clock sleeps.
- **589 valid files and 9,012 seek windows remain byte identical to libvorbis:** 60 bundled files / 1,074 windows, 528 pinned upstream files / 7,920 windows, and one historical floor0 file / 18 windows.
- **All 61 duration, preview-snap, and seek timing records match** a fresh baseline run and the previous recorded validation, including the legacy missing-granule fixture.
- The previous 66-case sequential recovery matrix is unchanged in every native status, cursor, dimension, and PCM hash: 62 cases reach EOF and match sequential libvorbis exactly; the same four inconsistent cleared-EOS variants fail to open; none fail during decoding.
- Formatting, independent source review, and `git diff --check` pass.

## Valid-file performance guard

Baseline and candidate use the same release harness, Windows host, native build configuration, and affinity mask `0x10`. Builds and correctness runs completed before timing. Each process warms the operation and reports medians of 15 duration/open operations, seven preview operations, and three full decodes. Preview includes snapping, opening, seeking, and decoding the initial preview audio. The four-file screen has three alternating process medians per version.

| File | Baseline full decode | Candidate full decode | Change | Baseline preview | Candidate preview |
|---|---:|---:|---:|---:|---:|
| Credits | 96.9687 ms | 97.4031 ms | +0.45% | 2.4537 ms | 2.4323 ms |
| SRPG10 | 236.8670 ms | 239.0864 ms | +0.94% | 4.9269 ms | 4.7590 ms |
| Company | 7.5678 ms | 7.6455 ms | +1.03% | 1.5104 ms | 1.4804 ms |
| Boom | 1.3359 ms | 1.3214 ms | −1.09% | 1.4895 ms | 1.4553 ms |

Credits opening increased from 1.2043 to 1.2543 ms in that screen, prompting one focused recheck with three ABBA groups, or six process medians per version. The recheck recorded:

- Full decode: **96.3445 → 98.3168 ms (+2.05%, 1.9723 ms)**.
- Opening: **1.19205 → 1.21565 ms (+1.98%, 23.60 µs)**.
- Duration probe: **0.40025 → 0.42315 ms (+5.72%, 22.90 µs)**.
- Preview: **2.3961 → 2.4045 ms (+0.35%, 8.40 µs)**.

This correctness change includes small observed slowdowns. The opening recheck reduces the initial 50 µs difference but does not establish zero cost. The cause of the valid-file timing variation is unresolved; additional seek recovery work runs only on exceptional intervals, while code layout and the shared page-reading helper also changed. These narrow measurements do not establish another throughput optimization or a new comparison with FFmpeg. Both the initial screen and the recheck are retained.

## Reproduction

From the repository root:

```powershell
cargo test --offline -p deadlib-audio-decode-vorbis --test recovery
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery
cargo test --offline -p deadlib-audio --test playback
cargo test --offline -p deadlib-audio-decode-vorbis -p deadlib-audio-decode -p deadlib-audio -p deadsync-audio-stream

cmake --build target/deadlib-audio-reference/vorbis-oracle-build --config Release --target deadlib_vorbis_oracle --parallel 4
$env:DEADLIB_LIBVORBIS_ORACLE = (Resolve-Path target/deadlib-audio-reference/vorbis-oracle-build/Release/deadlib_vorbis_oracle.exe).Path
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery recovery_pcm16_matches_pinned_libvorbis -- --ignored --nocapture
```

The JSON embeds the private Rust harness and Python sources. They regenerate the mutations, perform ordered PCM requests, classify metadata reports, compare the established valid/recovery corpora, and run paired timings. The local run used:

```powershell
cargo build --offline --release --manifest-path target/audio-decoder-ab/vorbis-linear-open/worktree-verified/Cargo.toml --bins
python target/audio-decoder-ab/seek-20261130/check-seek-windows.py
python target/audio-decoder-ab/seek-20261130/summarize-windows.py
python target/audio-decoder-ab/seek-20261130/check-existing-damage.py
python target/audio-decoder-ab/recovery-20261130/check-pcm.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/vorbis-recovery-pcm.exe seek-after
python target/audio-decoder-ab/recovery-20261130/check-timing.py target/audio-decoder-ab/vorbis-linear-open/worktree-verified/target/release/codec-timing-audit.exe seek-after
python target/audio-decoder-ab/seek-20261130/bench-valid.py
python target/audio-decoder-ab/seek-20261130/bench-valid.py credits
```

The baseline release executables were copied before changing the implementation. For a fresh reproduction, build the same harness against `2fc25d215` and the candidate separately, update its absolute Cargo dependency path, and retain each binary before rebuilding. The native window harness consumes a whole returned packet but clips written PCM to the requested 1,024 frames; its final cursor can therefore exceed the end of the clipped output. The immediate seek cursor and first complete packet metadata are recorded separately.

## Remaining work and limits

An EOS-only timestamp after page loss cannot independently identify both the start of the surviving audio and its final trim. That existing policy remains. The four formerly rejected inconsistent EOS-flag variants also remain rejected.

Damaged-file preview snapping is unchanged; this work does not establish exact preview boundaries for every combination of page loss and missing granules. The worker's existing Ogg bypass for starts below one second still decodes and drops from the beginning. That sequential path is outside the new seek-clamp behavior.

The remaining performance gaps, including the observed small valid-file slowdowns, and physical device-clock validation remain. Software worker/render tests verify sample selection and timing maps; they do not measure driver buffering, jitter, audible latency, or device-clock drift. Damage coverage is four bundled stereo sources plus targeted native fixtures, rather than all malformed, chained, or multiplexed layouts.
