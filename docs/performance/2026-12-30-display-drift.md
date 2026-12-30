# Display timing with VSync off

On this 240 Hz Windows desktop, I could not reproduce a sustained shift
of a few milliseconds between 0.6.1641 and 0.6.1743. The sample used
to update gameplay was typically about 9.1 ms old when Windows reported
the image displayed. That delay stayed roughly constant. It includes
the Windows presentation path and cannot determine an audio offset.

## Longer comparison

Each run captured 90,000 draws and used the same 50 seconds of the chart
from 2 s up to 52 s. The table gives timing in milliseconds. Phase is
the difference between elapsed display time and the song time in the image.
An increase means the displayed chart fell behind. The peak column checks
for short shifts that would disappear in a start-to-end comparison.

| Native Vulkan | Version | Median sample age | Change in phase | Peak 100 ms shift | Images over 1 ms | Images over 2 ms | p95 motion error |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Immediate | 0.6.1641 | 9.080 | +0.059 | 0.251 | 8 / 11998 | 0 | 0.619 |
| Immediate | 0.6.1743 | 9.093 | +0.061 | 0.232 | 10 / 11999 | 0 | 0.653 |
| Mailbox | 0.6.1641 | 9.070 | +0.044 | 0.269 | 19 / 11998 | 1 | 0.636 |
| Mailbox | 0.6.1743 | 9.082 | +0.014 | 0.226 | 14 / 11999 | 2 | 0.657 |

Across these four captures, song time lost 0.056 to 0.058 ms relative to
the host clock. All four reported zero audio underruns, sanity failures
and clock fallbacks. Every Vulkan draw in the comparison windows had a
unique PresentMon event.

### Brief timing changes in Mailbox

Three images exceeded 2 ms in the long Mailbox pair. Each was back
within 0.18 ms of baseline on the following image. The
[outlier log](2026-12-30-display-drift-outliers.csv) also includes the
short runs. Times below are in milliseconds unless marked in seconds.

| Version | Song (s) | Late by | Sample to present event | Event to display | Previous gap | Following gap |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0.6.1641 | 23.599 | 2.689 | 0.458 | 11.289 | 4.225 | 4.121 |
| 0.6.1743 | 18.628 | 3.403 | 0.415 | 12.069 | 7.054 | 1.271 |
| 0.6.1743 | 21.804 | 2.012 | 0.332 | 10.770 | 6.346 | 1.994 |

On 0.6.1743, sample to draw return stayed below 0.7 ms on both frames.
The additional time appears between the present event and Windows' display
timestamp, normally about 8.72 ms. Each longer interval was followed by
a short one. The two intervals combined span about two refreshes. These
timestamps alone cannot distinguish actual scanout behavior from variation
in event timing. On 0.6.1641 the display intervals were close to normal
but the displayed frame used an older sample. One run per build is too
little to infer a change in the frequency of these rare events.

## Cross-version comparison

Each row below uses seconds 2 through 14, excluding the endpoint, from
one separate capture. All times are in milliseconds. The small differences
between runs are descriptive. A single run per case cannot establish a
ranking between closely matched builds.

| Renderer | Policy | Version | Median sample age | Peak 100 ms shift | p95 motion error | p99 display gap |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| Vulkan (wgpu) | Mailbox | 0.6.177 | 9.443 | 0.310 | 1.089 | 4.260 |
| Vulkan | Mailbox | 0.6.177 | 9.073 | 0.162 | 0.867 | 4.254 |
| Vulkan | Mailbox | 0.6.1641 | 9.072 | 0.159 | 0.624 | 4.259 |
| Vulkan | Mailbox | 0.6.1743 | 9.075 | 0.183 | 0.651 | 4.265 |
| Vulkan (wgpu) | Immediate | 0.6.177 | 9.444 | 0.306 | 0.978 | 4.248 |
| Vulkan | Immediate | 0.6.1641 | 9.081 | 0.211 | 0.606 | 4.246 |
| Vulkan | Immediate | 0.6.1743 | 9.099 | 0.244 | 0.660 | 4.251 |
| OpenGL | Mailbox | 0.6.1641 | — | — | — | 4.252 |
| OpenGL | Mailbox | 0.6.1743 | — | — | — | 4.243 |

Version 0.6.177 offered both wgpu and native Vulkan. In 0.6.1641 the old
wgpu name already selected native Vulkan. In the 0.6.177 Mailbox comparison,
native Vulkan gave a smaller typical motion error, while its game clock had
one isolated backward reading that did not reach the display. The raw
outlier is included in the CSV. These results leave the reported uneven
motion on another system unresolved.

OpenGL events sometimes occurred outside the CPU swap call. For example,
36 of 15,829 driver events in the current window fell outside a draw
altogether. For both OpenGL runs the report uses the full display event
stream for cadence and leaves per-image song timing blank. The game
requested Mailbox. The current GL backend reported Immediate and the older
build reported unknown. The display gap alone cannot show whether the
notes moved evenly.

## How to read the traces

- [Run summaries](2026-12-30-display-drift.csv) include build hashes,
  coverage counts, requested and resolved modes, percentiles and maxima.
  [One-second medians](2026-12-30-display-drift-seconds.csv) show changes
  through each capture.
- The [gameplay trace](2026-12-30-gameplay-audio-present.md) supplies the
  mapped audio sample's host time and song time at the gameplay update.
  `NoteScrollClock=RawAudio` uses that raw clock for note travel. The
  separate stabilizer's reported error is excluded.
- [PresentMon 2.6.1](https://github.com/GameTechDev/PresentMon/releases/tag/v2.6.1)
  recorded the game PID with [v1 metrics](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/README-ConsoleApplication.md).
  Following the [CSV definitions](https://github.com/GameTechDev/PresentMon/blob/v1.9.2/README.md#csv-columns),
  convert `QPCTime` using the captured performance counter frequency and add
  `msUntilDisplayed` for non-dropped events with a positive display delay.
  Each Vulkan draw needed exactly one event inside its draw interval.
  Current Vulkan also required each shown event to fall inside the recorded
  present call. We discarded early captures with missing events and increased
  the ETW buffer before repeating them.
- Sample age is display time minus audio sample host time. Audio change
  measures song progression minus host elapsed time at 1x across all draws.
  Audio deviation measures the absolute distance from each second's median
  of song time minus host time.
- Phase uses each displayed image's song time. Subtract the median difference
  between display time and song time in the first three seconds of the
  analysis window to remove the arbitrary clock origin. The 1 and 2 ms
  counts use absolute distance from this baseline. The peak uses the largest
  absolute median across non-overlapping 100 ms song-time bins.
  Each change column compares the median of the last three one-second
  medians with the median of the first three.
- Motion error is the absolute difference between the song-time advance
  and the display interval for two successive shown images. It approximates
  uneven travel at constant BPM and speed. A long gap exceeds 1.5 refresh
  intervals, or 6.25 ms at 240 Hz.

## Scope and reproduction

The host ran Windows 11 on a Xeon E5-2696 v4 and GTX 1650 SUPER with
NVIDIA 610.88. All cases used a 1600 × 900 window on a 1920 × 1080
240 Hz desktop. VSync and the frame cap were off. Every displayed event in
the selected windows used `Composed: Copy with GPU GDI`. The game submitted
many more frames than Windows displayed. The [fullscreen and window placement
follow-up](2026-12-30-vulkan-window.md) compares that behavior across modes
and checks the impact of crossing a monitor boundary.

All builds used the same silent 48 kHz PCM, shared WASAPI device clock
with QPC, synthetic 180 BPM chart, 1x autoplay, raw note clock, -8 ms
global offset and zero visual delay. The benchmark isolates its data in
`target/audio-present`. It measures Windows display events and the game's
clock. It cannot measure light from the panel, sound at the speakers,
physical input latency, or the effect of a different chart or driver.

Build the current instrumented tree (`3a0ee34bf` plus the trace changes)
and separate checkouts of `v0.6.177` (`a02f65c23`) and `v0.6.1641`
(`ecc93ee8e`). Apply the minimal snapshot and draw timing patch only in
the older checkouts. Run the build command in each tree. Keep the matching
assets beside each executable.

```powershell
# Older checkouts only, using the path to the current tree
git apply --unidiff-zero C:/GitHub/deadsync/scripts/present-clock-legacy.patch

# Each tree
$env:CARGO_PROFILE_RELEASE_LTO = "off"
cargo build --locked --offline --release --bin deadsync
```

From the current tree, use Python 3.10+ and the PresentMon console
executable at `target/PresentMon-2.6.1-x64.exe` or specify `--presentmon`.
Choose a fresh name per capture. Adjust `--monitor` and `--refresh`
(millihertz) to match the display. Examples use the locally saved binaries.

```powershell
python scripts/benchmark_drift.py old-wgpu --exe target/audio-present/builds/177/deadsync.exe --renderer "Vulkan (wgpu)" --frames 31000
python scripts/benchmark_drift.py old-native --exe target/audio-present/builds/1641/deadsync.exe --mode immediate --frames 90000 --end 52
python scripts/benchmark_drift.py current-native --mode immediate --frames 90000 --end 52
python scripts/benchmark_drift.py old-native current-native --report-only --end 52
```

Use `--mode mailbox` for the other long pair. Short runs used 31,000
draws for OpenGL and wgpu, 37,000 for native Mailbox and 38,000 for
native Immediate. Increase the count if needed to cover the same song
window. Each report writes `drift.csv`, `drift-seconds.csv` and
`drift-outliers.csv` under `target/audio-present`. The published CSVs combine the two window lengths.
