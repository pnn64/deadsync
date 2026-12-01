# Native Vorbis playback across damaged pages, 2026-12-01

Music playback now preserves the source clock when it begins in healthy audio and later crosses damaged Ogg pages. It keeps the healthy prefix, skips unavailable overlap, and resumes only when the surviving audio has a verified source position. Buffered resampling and pitch-preserving output is limited to the confirmed source interval before its processing state resets. An ambiguously timed terminal tail is declined without inventing PCM or a timing map.

The baseline is `2c4ddba87d396d5789d26165fa82d91215ef10f2` (`fix(audio): complete rate and pitch changes after EOF`). This closes the healthy-start crossing case left open by the earlier terminal-seek report. The change is a correctness update. No new throughput, startup, FFmpeg, or physical-device performance comparison was performed.

[The results JSON](2026-12-01-vorbis-playthrough-recovery-results.json) preserves all 464 ordered crossing requests, packet spans and PCM hashes, the 96 healthy worker comparisons, full test records, corpus and compatibility reports, source and binary hashes, fixture metadata, and private reproduction sources. The report date uses Europe/Paris. Checks ran on the same Windows host as the preceding work.

The committed implementation failed the new direct playback regression. Deleting Credits page 64 and beginning 257 healthy frames before it produced the wrong first sample after the healthy prefix: interleaved sample 514 was 3,246 instead of -5,575. The old path continued overlap synthesis through the loss and counted emitted frames without establishing the surviving audio's source time. This was reproduced against committed production code before implementing the fix.

The native decoder now provides `read_packet_timed` alongside its existing sequential method. At a forward transport gap, it uses the existing recovery machinery to locate a surviving overlap interval. A known non-EOS granule, or a genuine known nil EOS with no completed packets, can establish that interval. The first complete survivor primes fresh overlap rather than bridging to pre-loss synthesis. Delayed anchors and a second gap are handled by the same candidate-reset rules used for seeks.

Playback recovery seeds its lower bound from the already accepted source position and previous block size. It does not treat an unanchored physical tail as a verified clock. Audio-bearing EOS trimming can also leave the tail's position ambiguous; such a tail reaches EOF under the conservative playback policy. This is a refusal to assign a timestamp, not proof that no physical audio packets survive. Existing counted physical-EOF behavior for ordinary seeks remains unchanged.

`Reader::read_playback_packet_into` exposes each returned packet's retained source frame. Its cursor tracks the packet's source end. A forward cursor jump at EOF communicates a declined terminal tail even when no PCM is returned. Other formats retain their ordinary packet and cursor behavior through the shared entry point. The ordinary Vorbis read API retains its established sequential PCM and counting policy. Callers must use one read method between opens or successful seeks; the linear native reader rejects policy mixing and a successful seek resets that selection.

The music worker detects a source discontinuity before feeding the recovered packet to its processing stages. It retains that packet, finishes the old interval, publishes only complete output-frame intervals within the last confirmed source time, and then resets before consuming the new input. The first resumed map starts at the recovered source position. Missing audio is skipped; the worker does not insert a silent interval. Trimming toward a cut now follows source positions so a recovered jump cannot be mistaken for an equivalent count of emitted samples.

Draining at the detected boundary alone was insufficient for short SOLA windows. A short onset can produce output whose nominal rate-1.2 clock already runs beyond the input received so far. The intermediate implementation failed a 257-frame-prefix regression at interleaved sample 424, yielding -2,029 instead of the expected resumed sample -5,575. That log is an intermediate-candidate failure, not a second run of the committed baseline. Its retained worker source documents the issue; it is not a complete historical checkout.

Processed Vorbis output is now published only as far as contiguous source input confirms its clock. At most one produced chunk's unconfirmed remainder stays in the existing output buffer. Later contiguous input releases that remainder without changing PCM. A detected gap or declined tail discards its unconfirmed portion before resetting the old processing state. The already confirmed prefix is published immediately. Ordinary EOF keeps the established finish behavior.

Held output retains its producing generation and time step. A rate or pitch control that supersedes it retires the remainder with its original cut, fade, and source-time accounting. Fades apply once to the produced chunk before it is split, preserving the existing interpolation. A transition from processed output to the direct path starts direct PCM at the packet's actual source frame. The ordinary initial/direct-only fractional-cut convention is preserved.

The worker also tracks whether a processing stage received input. An empty converted cut must not finish an unused resampler and create padding with an apparent source clock. Regressions cover a 44.1 kHz WAVE cut beyond EOF rendered at 48 kHz and ambiguous terminal Vorbis replacements at 48 kHz. They verify silence, removal of old-generation maps and queued audio, and successful reuse by a later generation.

The extended playback integration test covers eight direct damage cases using Credits and the continued-packet Training asset, both CRC corruption and page deletion, and healthy prefixes of one or 257 frames. It compares 2,048 output frames and their timing maps with intact source PCM, with the first verified resumed frames fixed at 304,832 and 93,824 respectively. Five processed cases cover 44.1-to-48 kHz resampling, rate-1.2 pitch preservation with 257- and 4,097-frame prefixes, and ambiguous terminal tails. Independent WAVE controls use the same intact PCM and the same eight-frame input pre-roll, with a fresh control for the recovered suffix. Comparisons include every sample, map interval, time step, and trailing silence.

Healthy intact Vorbis and WAVE controls additionally match at rate 1.2 with both native and converted output rates. A live test begins processed playback, retains active and queued audio while paused, changes to rate 1.0, and waits for the exact new generation. It then verifies 1,024 varying direct frames against a fresh intact sequential decode at the reported integral source position. The new maps are contiguous and advance by exactly one native source frame. This tests observable PCM/clock agreement; it does not force the specific internal held-output interleaving or require one resume frame across the retired queue. Its reference uses separate native decoder state, not an external oracle.

The wider crossing matrix uses four bundled assets and 96 fixture cases, including four clean controls. All 464 ordered requests pass. There are 20 fresh-open requests; the others cover seeks before and inside the loss, verified survivor starts, and repeated backward requests in the same reader.

| Layout | Requests | Failures |
|---|---:|---:|
| Ordinary page layouts, including clean controls, continuation, delayed granules, and multiple-page loss | 312 | 0 |
| Audio-bearing EOS is the only remaining anchor | 36 | 0 |
| Known nil EOS anchors unknown survivor granules | 44 | 0 |
| Unknown survivor tail with the final EOS removed | 36 | 0 |
| Nil EOS with no surviving tail overlap | 36 | 0 |
| Total | 464 | 0 |

Expected healthy and resumed PCM comes from the intact pinned C libvorbis decoder. Survivor packet positions come from independently recorded intact packet endpoints, including the continued-packet skip. The harness verifies all emitted packet clocks and cursor outcomes as well as complete requested PCM. Terminal refusal expectations specify the chosen conservative policy. Damaged libvorbis seek output is not treated as an unqualified source of truth for ambiguous tails.

The healthy worker comparison checks 96 static configurations of Credits: two cuts with a quarter-frame fractional start, rates 0.8, 1.0, 1.2 and 2.0, pitch preservation enabled and disabled, 44.1 and 48 kHz output, and three fade combinations. Every 8,192-frame PCM result is byte identical. The largest per-frame source-clock difference is approximately `3.55e-15` seconds, below the `1e-10`-second clock tolerance; the step tolerance is `1e-12` seconds per output frame. The baseline audio crate is copied from commit `2c4ddba8`, with only package name and dependency paths adjusted. Both workers share the current decoder and unchanged core/platform backends, so this is a worker compatibility check rather than two wholly historical engine builds. Decoder compatibility is established separately.

Validation completed successfully:

- **292 normal tests passed, zero failed**, across `deadlib-audio-decode-vorbis`, `deadlib-audio-decode`, `deadlib-audio`, and `deadsync-audio-stream`, with no compiler warnings. Five native tests and two adapter tests are new; the existing global-clock playback test is extended.
- The pinned-libvorbis external-oracle test passed separately. The normal suite reports 90 ignored tests; one is that separately executed test, leaving 89 existing manual/external tests unexecuted.
- **589 valid files match pinned libvorbis in both read policies**, including 1,178 full-file decodes and 9,012 seek checks per policy, or 18,024 combined checks. These are the same targets executed through two policies, not 18,024 distinct targets.
- All **61 duration, snap, and seek timing records** match fresh baseline output and the retained historical reference, including the legacy missing-granule fixture.
- All **24 terminal fixtures** retain identical ordinary sequential PCM hashes, dimensions, status, duration, and final cursor. The **52 historical sequential-damage metadata rows** also remain unchanged.
- Fresh direct and snapped compatibility reports each contain **432 unchanged rows**: 56 duration rows and 376 seek rows. These are metadata compatibility diagnostics, not 432 independent PCM window comparisons per mode.
- The final source, live regression, and report were independently reviewed. Formatting and `git diff --check` pass.

| Valid corpus | Files | Seek checks per policy | Combined seek checks |
|---|---:|---:|---:|
| Bundled assets | 60 | 1,074 | 2,148 |
| Pinned upstream corpus | 528 | 7,920 | 15,840 |
| Historical floor0 fixture | 1 | 18 | 36 |
| Total | 589 | 9,012 | 18,024 |

The pinned revisions remain Vorbis `0657aee69dec8508a0011f47f3b69d7538e9d262` and Ogg `be05b13e98b048f0b5a0f5fa8ce514d56db5f822`. The oracle executable has SHA-256 `075149a7beeaa9c1b57a6f4aada7c4651ab095482dc4bd66a8fc03bc0fa6c761`. No new oracle code was needed. Production changes add no DSP arithmetic, dependency, unsafe code, or CPU requirement. Recovery reuses the existing page and packet limits and the worker's existing PCM buffers.

Tracked regressions can be reproduced from the repository root:

```powershell
cargo test --offline -p deadlib-audio-decode-vorbis --test seek_eos
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery
cargo test --offline -p deadlib-audio --test playback
cargo test --offline -p deadlib-audio-decode-vorbis -p deadlib-audio-decode -p deadlib-audio -p deadsync-audio-stream
$env:DEADLIB_LIBVORBIS_ORACLE = (Resolve-Path target/deadlib-audio-reference/vorbis-oracle-build/Release/deadlib_vorbis_oracle.exe).Path
cargo test --offline -p deadlib-audio-decode --test vorbis_recovery recovery_pcm16_matches_pinned_libvorbis -- --ignored --nocapture
```

The local extended checks used the following commands. Private harness and helper sources are embedded in the JSON so the results do not depend solely on untracked scripts. Reference builds, upstream corpus generation, and external fixture fetching are documented in the tracked [oracle README](../../crates/deadlib-audio/decode/vorbis/tests/oracle/README.md).

```powershell
python target/audio-decoder-ab/crossing-20261201/prepare-worker-parity.py
python target/audio-decoder-ab/crossing-20261201/check-worker-parity.py
python target/audio-decoder-ab/crossing-20261201/validate-release.py
python target/audio-decoder-ab/crossing-20261201/validate.py suite
python target/audio-decoder-ab/crossing-20261201/validate.py oracle
python target/audio-decoder-ab/crossing-20261201/package-results.py
```

`prepare-worker-parity.py` creates the committed reference once and refuses to overwrite an existing reference directory. `validate-release.py` builds the private release harness, then runs `check-crossing.py`, `check-guards.py`, and the three valid-corpus checks sequentially. `package-results.py` is the frozen packaging command for this run: it verifies the saved results and intentionally requires the uncommitted candidate's original HEAD, `2c4ddba8`. Packaging a new run from a committed candidate requires updating that historical identity guard and the expected recorded identities.

The baseline decoder executables were built and saved before changing production code. A fresh reproduction should build the applicable private harness against `2c4ddba8` and the candidate separately, update absolute dependency paths, and retain each binary before rebuilding. Recorded binary identities apply to this host/toolchain; fresh builds need their own identities.

The crossing fixture inputs contain all 64 ordinary case descriptions and 24 terminal case descriptions from the preceding EOS run. Before running restored private helpers, materialize the case lists from `historical_fixture_inputs` under their recorded `eos-20261201/seek-windows.json` and `eos-20261201/after-eos.json` paths, preserving each list under its `cases` key. The ordinary fixtures are rebuilt directly from source assets and verified against their recorded hashes. After building the candidate harness and pinned oracle, run the included `eos-20261201/check-eos.py after` to regenerate the terminal fixtures before `validate-release.py`; that generator also uses the included `seek-20261130/seek_oracle.py`. Removing the final known nil EOS generates the eight additional unanchored-tail fixtures. Historical metadata guards require the retained archived adapter executables identified by hash, and the 61-row timing reference preserved in the JSON. The corpus source paths and hashes are included; external corpus files and executable binaries themselves are not embedded.

The final release corpus run completed during the connector interruption. Its retained exit status and saved logs were collected after reconnecting; it was not rerun merely to recover terminal output. The final expanded suite ran after the last live-test patch and formatting. The worker comparison's recorded production-source hash matches the final worker source.

Remaining work includes broader malformed, variable-block, chained, and multiplexed recovery coverage; the remaining measured FFmpeg performance gaps and startup variation; and physical device buffering and clock validation. The synthetic native cases concentrate on long-block packets, and this work is not exhaustive fuzz coverage. Software checks establish PCM selection and timing-map behavior; driver latency, callback jitter, audible effects, and device-clock drift remain unmeasured.
