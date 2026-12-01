# WASAPI shared device-clock correlation, 2026-12-01

WASAPI shared playback now anchors submitted audio to the endpoint's reported stream position and its correlated QPC timestamp. After the first 100 ms of reported device progress on the tested Windows endpoint, the old clock ran ahead of that reference by a signed median of **5.801 ms with modern shared initialization** and **4.174 ms with legacy shared initialization**. The final implementation's signed medians were **0.008101 ms** and **0.007900 ms**, respectively. Within that measurement window, its largest observed absolute errors were **0.018900 ms** in ordinary playback and **0.029000 ms** in the separate forced-starvation run.

These are short, silent measurements against the Windows endpoint's API clock. They establish the correction on this endpoint and exercise the production submission and core clock paths. They do not measure acoustic output, loopback latency, long-term drift, or end-to-end audiovisual synchronization. No decoder PCM or throughput claim is made.

The production baseline is `6eb40c3e6a29743ebbd5e6eeea76fd52d5256fe7`. [The results JSON](2026-12-01-wasapi-device-clock-results.json) preserves all **8,915 sample rows** from the six accepted runs, their commands and summaries, final source and executable hashes, canonical baseline Git blob hashes, validation logs, and the diagnostic and packaging sources. Rows are compact arrays with named columns. The final normal and starvation runs contribute 2,972 rows; 2,815 qualify for their reported summaries.

The default endpoint was `Speakers (High Definition Audio Device)`, at **48,000 frames per second**. Modern `IAudioClient3` shared initialization selected a 128-frame period and reported a 280-frame buffer. The forced legacy shared path reported a 1,056-frame buffer. Both clocks reported a frequency of 384,000 device units per second; the implementation uses that reported frequency instead of assuming positions are frame counts. The native smoke log records the selected modern period and both initialization paths.

Each accepted diagnostic invocation ran modern and legacy shared playback for approximately two seconds apiece, using the Cargo test profile (`unoptimized + debuginfo`). It primed a silent buffer, then called the production `write_frames` path on each available output event. Immediately after each write, it obtained a fresh `IAudioClock::GetPosition` pair and evaluated the published core clock at that pair's QPC time. The comparison is:

```text
reference frames = device position × client sample rate / device clock frequency
error frames     = core inferred session frames − reference frames
```

A positive error means the core clock is ahead. The table reports the median of signed errors and the maximum absolute error, both in frames. The median uses the sorted upper middle element at index `n / 2`, as the diagnostic does. Summaries exclude non-finite inferred values and the first **100 ms of reported device progress**: reference positions below 4,800 frames. This is not a claim about all of the first 100 ms of wall-clock startup. Those startup rows remain in the JSON.

| Implementation and shared path | Normal signed median | Normal maximum absolute | 50 ms starvation signed median | 50 ms starvation maximum absolute |
|---|---:|---:|---:|---:|
| Baseline, modern | 278.439204 | 298.796832 | 248.434974 | 297.928032 |
| Baseline, legacy | 200.368633 | 434.843962 | 213.434314 | 448.499657 |
| Intermediate submission counter only, modern | 0.086532 | 5.277309 | 0.042675 | 197.638630 |
| Intermediate submission counter only, legacy | 0.121551 | 16.722183 | 0.092404 | 572.555963 |
| **Final, modern** | **0.388832** | **0.776016** | **0.388784** | **1.392000** |
| **Final, legacy** | **0.379184** | **0.907184** | **0.388800** | **1.387200** |

The baseline comparison uses `clock-reference` and `clock-stall-baseline`. The middle rows use `clock-after` and `clock-stall-after`; they describe an investigated intermediate candidate, not the final result. The final rows use `clock-final` and `clock-stall-final`. There is one accepted invocation per implementation/scenario, with both shared paths in each invocation. The many callback samples are observations within those runs, not independent repeated trials or a confidence interval.

For the starvation scenario, the diagnostic deliberately stopped submitting for 50 ms once, after approximately 500 ms of each path's run. The recorded QPC gaps were about 50.3–50.6 ms. At empty-buffer observations, the endpoint position stopped at the number of frames already submitted, and remained fixed through the first refill callbacks. The retained samples did not show the endpoint position advancing beyond the local submitted count. This observation supports keeping the existing per-stream origin on this endpoint; it does not establish a general rule for every driver's silence insertion or indexing behavior.

The intermediate candidate corrected the large steady bias, but its worst starvation errors rose to **197.639 frames, or 4.117 ms**, on modern shared playback and **572.556 frames, or 11.928 ms**, on legacy shared playback. During refill, successive future playback anchors carried different queue delays. The core's existing interpolation across those anchors could turn that queue-delay change into a false frame-rate estimate. A small normal median alone would have missed this failure. The final policy addresses it, with starvation maximum errors of **1.3920 frames / 0.0290 ms** and **1.3872 frames / 0.0289 ms** in the recorded runs.

The original backend obtained both device position and QPC but used only QPC plus current padding to estimate when a submitted block would play. Microsoft's [GetCurrentPadding contract](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclient-getcurrentpadding) describes unread frames in the endpoint buffer. That count does not itself account for all progress between the engine reading a frame and the endpoint reporting it played. [GetPosition](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclock-getposition) instead supplies a stream-relative device position with a corresponding QPC timestamp in 100 ns units; [GetFrequency](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclock-getfrequency) supplies its compatible rate.

The new [shared clock conversion](../../crates/deadlib-audio-backend-wasapi/src/clock.rs) computes the estimated playback time of the next submitted frame as:

```text
anchor ns = QPC_100ns × 100
          + submitted frames × 1,000,000,000 / client sample rate
          − device position × 1,000,000,000 / device clock frequency
```

The submitted-frame counter belongs to one initialized audio client. It starts at zero when the client is created and advances only after successful [`ReleaseBuffer`](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiorenderclient-releasebuffer), which queues the packet. This keeps it in the device clock's stream-relative coordinate system even when the process's global rendered-frame counter is already nonzero or the device is reopened. The conversion uses `u128` integer arithmetic; it subtracts device time after adding QPC, preserving negative stream offsets without unsigned underflow or premature clamping. Only the resulting host timestamp saturates.

The [core renderer](../../crates/deadlib-audio-core/src/render.rs) has an explicit `render_with_device_clock` path. It publishes the correlation policy with the existing coherent callback-window snapshot. For that policy, [position evaluation](../../crates/deadlib-audio-core/src/position.rs) projects from the latest anchor at the nominal sample rate on either side of the anchor, bounds the result by track start and the rendered callback endpoint, and avoids combining a stale previous future anchor with the new observation. Integer subtraction precedes conversion to floating point for relative host-time and frame-origin deltas, preserving small differences at large absolute counters. Ordinary render calls clear the policy and keep the existing buffer-timing behavior.

The backend opts into this path only for a nonzero shared-mode device position. Position zero retains the earlier QPC-plus-padding estimate. Microsoft documents that a newly started stream can remain at position zero briefly before data reaches the device; this startup interval is not made exact by the change. Exclusive mode keeps its prior path and was not measured here. No inference about untested drivers or arbitrarily long interruptions follows from the observed 50 ms refill behavior. Between fresh observations, the core still extrapolates at the nominal rate.

Software validation of the measured implementation in `target/audio-decoder-ab/integration-20261201/clock-policy-unit-final.json` records **166 normal test passes, zero failures, and six ignored tests**, across `deadlib-audio-core` and `deadlib-audio-backend-wasapi`. That combined command and both final native diagnostic invocations reported **no compiler warnings**. The focused clock coverage includes:

- Device-unit conversion, signed offsets and final saturation, frame differences beyond `2^53`, zero-rate rejection, and a fresh submission origin for each client.
- Modern and legacy refill examples with stale previous anchors, including anchors still in the future and anchors already elapsed.
- Small relative deltas at large absolute host times and frame origins, track-start and emitted-end bounds, and a missing-anchor case.
- An ordinary render following a correlated render, verifying that the default policy is restored and global emitted-frame accounting remains intact.

The two ignored native smoke tests, `legacy_shared_stream_renders` and `modern_shared_selects_driver_minimum`, passed before the clock implementation changed. The final ignored `device_clock_tracks_rendered_frames` diagnostic then passed twice, once normally and once with the forced stall; each invocation exercised both shared initialization paths. This is one diagnostic test repeated under two scenarios, not four additional unique tests. Its final assertion requires an absolute median error below one millisecond. The tighter medians and maxima reported above are computed observations, not that assertion's threshold. The intermediate 33-pass WASAPI-only run overlaps the final 166-pass suite and is not added to it.

After those measurements, review found that two ordinary WASAPI tests could concurrently publish the process-wide render clock: `write_frames_overwrites_one_packet_without_allocating_or_touching_guards` and `shared_frame_count_advances_only_after_a_successful_release`. A shared test-only mutex now serializes them. This guard postdates the measurements; production, core, and native diagnostic sources are unchanged. The later `cargo test --offline -p deadlib-audio-backend-wasapi` check in `wasapi-test-synchronization.json` passed **33 tests, zero failures, six ignored**, with no warnings. These checks overlap the original 166 passes and do not increase that total. The original combined-suite record and device results remain preserved; no later device-clock run is claimed.

Independent source review found no blocking issue in submission origin, successful-release accounting, frequency conversion, integer precision, coherent publication, default-policy reset, or startup/exclusive routing. That review is separate from the recorded test and endpoint executions.

The history is retained with explicit classifications. `clock-before` failed because the initial diagnostic unwrapped an unavailable startup position. `clock-baseline` completed but used the wrong global origin for its legacy session; neither supplies comparison evidence. `clock-reference` corrected those diagnostic problems. The first core-policy build, `clock-policy-unit`, failed because the integration fixture that includes production renderer source needed the new module/type imports. Its compile errors and warnings remain in the results as an intermediate failure; no tests ran in that attempt. The corrected final suite is the 166-pass result above.

Baseline and intermediate measured executables were not preserved or hashed at execution time, and their complete source snapshots are unavailable. The baseline commit and canonical Git blob hashes identify the baseline production code, with Git's canonical byte representation; they do not identify the measured executable or reconstruct the earlier diagnostic exactly. The final production sources and executables remained unchanged from the combined suite through both final native runs. Before rebuilding the later synchronized tests, all **nine measured executables** were copied into `target/audio-decoder-ab/device-clock-20261201/measured-final`, with every hash checked before and after copying. The results now reference these preserved copies and retain their original runtime paths. The measured WASAPI executable's SHA-256 remains `ee56247322e6beb9eac6ee9ade0627236571aceffc861b3df8e44c6fa1e7ab78`.

The archive also preserves the WASAPI performance-test source used during measurement as `measured-final/wasapi-performance.rs`. The JSON records that source and its hash separately from the current mutex-guarded test source and the later verification binaries. Production/core/native-diagnostic source hashes are unchanged. Raw and LF-normalized source hashes, raw log hashes, the archive manifest, and the final diagnostic source remain included, so the later test-only rebuild cannot silently replace the identity of the measured executable.

Reproduce the relevant checks from the repository root on Windows with an output endpoint available:

```powershell
cargo test --offline -p deadlib-audio-core -p deadlib-audio-backend-wasapi

$env:DEADLIB_WASAPI_CLOCK_STALL_MS = '0'
cargo test --offline -p deadlib-audio-backend-wasapi device_clock_tracks_rendered_frames -- --ignored --test-threads=1 --nocapture

$env:DEADLIB_WASAPI_CLOCK_STALL_MS = '50'
cargo test --offline -p deadlib-audio-backend-wasapi device_clock_tracks_rendered_frames -- --ignored --test-threads=1 --nocapture
Remove-Item Env:\DEADLIB_WASAPI_CLOCK_STALL_MS
```

The baseline native smoke command was `cargo test --offline -p deadlib-audio-backend-wasapi native_tests:: -- --ignored --test-threads=1 --nocapture`. Retained private logs are under `target/audio-decoder-ab/device-clock-20261201`. The embedded `package_clock_evidence.py` parses and hashes those records, checks every reported accepted-run summary against the raw rows, and creates the results JSON without building, testing, decoding, or opening an endpoint. Its recorded packaging command is `python target/audio-decoder-ab/device-clock-20261201/package_clock_evidence.py`.

Further physical timing work still needs acoustic or loopback evidence, longer drift observations, exclusive mode, and additional endpoint/driver combinations. These measurements close the demonstrated shared-mode API-clock bias and refill interpolation error on the tested endpoint; they do not establish those broader guarantees.
