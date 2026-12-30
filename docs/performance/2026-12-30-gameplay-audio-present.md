# Gameplay audio sample to present return

On this Windows system, **Vulkan Mailbox was the most consistent choice**.
Vulkan Immediate had nearly identical percentiles, yet every run blocked in
presentation twice near startup. The second stall occurred just after the
first note. It was easy to miss in a summary of FPS or even p99.9.

## What the trace measures

The start is the host timestamp of the mapped audio snapshot passed to the
gameplay update. The endpoint is when the backend's successful swap or
present call returns to the CPU. The trace also records draw entry and exit.
For Vulkan, the timestamp precedes any post-present queue wait. The code
reuses the backend timers and converts their instants to the monotonic audio
host time base during fixed captures.

These are submission timings. They cannot establish when pixels reached the
monitor or when sound reached the player. A Vulkan completion records when
the host observed queue progress. The analysis matches completed IDs to
submitted IDs and leaves unobserved completions out. It never uses a queue
completion as a display timestamp.

## Uncapped gameplay

Each cell is the median of three runs over song seconds 0 through 7,
excluding the endpoint. The latency columns are in milliseconds. The last
column is the single longest gap between successful returns across all three
runs in that window. Rates count successful calls per second.

| Backend and policy | Calls/s | p50 | p95 | p99 | p99.9 | Worst gap (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Vulkan Mailbox | 1,417 | 0.513 | 0.712 | 0.836 | 1.000 | 2.81 |
| Vulkan Immediate | 1,478 | 0.503 | 0.708 | 0.834 | 1.008 | 32.30 |
| OpenGL Mailbox | 1,021 | 0.773 | 1.492 | 2.014 | 2.792 | 8.26 |
| DirectX Mailbox | 240 | 0.357 | 1.741 | 1.969 | 2.365 | 7.23 |

DirectX attempted 14,635 draws and deferred 9,597 presentations in the
three seven-second windows. Its 5,038 successes stayed near the refresh
rate while the game loop ran faster. The latency distribution includes
only those successes. OpenGL varied from 536 to 1,252 accepted calls/s.
Neither it nor Vulkan deferred a presentation in those windows.

## The Vulkan Immediate stalls

The [stall log](2026-12-30-gameplay-audio-present-stalls.csv) includes
every successful present call taking at least 10 ms over each complete
trace, including lead-in. Only Vulkan Immediate crossed this threshold.

| Run | Lead-in present (ms) | Early-song present (ms) | Next visual clock lag (ms) | Recovery (ms) |
| --- | ---: | ---: | ---: | ---: |
| 1 | 44.81 | 31.98 | 15.86 | 47.75 |
| 2 | 43.28 | 28.93 | 12.70 | 44.37 |
| 3 | 46.47 | 27.44 | 11.54 | 42.55 |
| Longer run | 40.82 | 29.99 | 13.76 | 46.07 |
| 240 FPS cap | 36.28 | 24.86 | 8.86 | 41.13 |

The early-song calls started 0.16 to 0.27 seconds into the chart. The
last two columns describe the game's internal visual clock after that
stall. Recovery measures time from the following audio sample to the
first sample with less than 1 ms absolute visual clock error. The
lead-in stalls reached the visual clock's 20 ms lag limit in every run.
The longer trace continued through song second 40.34 without another
10 ms present. Capping the frame rate at 240 left both stalls in place.

The slow calls are localized to the swapchain presentation path around
`queue_present`. These data do not identify a driver, compositor or
application root cause. They also leave reports of continuously uneven
motion unresolved. A follow-up should compare displayed intervals under
the same window mode, refresh rate and driver.

These runs used `NoteScrollClock=RawAudio`. The stabilizer's error above
is diagnostic. Scrolling notes and judgments used the raw song clock.
The [display trace](2026-12-30-display-drift.md) compares what Windows
reported as displayed across versions.

## Reproduction

The [per-run CSV](2026-12-30-gameplay-audio-present.csv) records the
instrumented 0.6.1743 build based on `3a0ee34bf`. The host was a Windows
machine with a Xeon E5-2696 v4, a GTX 1650 SUPER, NVIDIA 610.88 and a
240 Hz display. All runs used a 1600 × 900 window, VSync off, Simply Love,
one autoplay player and shared WASAPI at 48 kHz. The fixture uses silent
PCM and a deterministic 180 BPM single chart with sixteenths, jumps and
holds. It runs the game and audio device with no video or song Lua.

The benchmark rotates four cases for three rounds and warms up 256 frames
per launch. It selects a common song-time window because the lead-in and
render throughput differ across launches. The first DirectX run collected
30,000 frames. Later runs use 12,000, which still covered the full window.
Both additional Immediate checks are separate from the three-run medians.

```powershell
$env:CARGO_PROFILE_RELEASE_LTO = "off"
cargo build --locked --offline --release --bin deadsync
python scripts/benchmark_present.py --label run01 --vulkan-checks
```

Use a unique label per build. Pass `--monitor` and `--refresh` for another
Windows display name or refresh rate in millihertz. The live case validates
the fixture, settings, display and audio output. Its isolated directories,
raw frame CSVs and build metadata live under `target/audio-present/`.
Use `--report-only` with the same label and options to regenerate the CSVs.

For a version comparison, include `v0.6.177`, `v0.6.1641` and the current
build. The first has a distinct `Vulkan (wgpu)` implementation. By
`v0.6.1641` that string was a compatibility alias. Record the resolved
backend at each revision and backport the trace fields before comparing
sample ages. This experiment measured only the current build.
