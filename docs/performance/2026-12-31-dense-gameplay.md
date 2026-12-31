# Dense gameplay with video and animated effects

**The heavy chart reproduced the historical Vulkan pacing problem.**
On this Windows system the current default Vulkan renderer performed
about as well as standard 0.6.1641. We also saw occasional long OpenGL
swaps even with a still background. The [OpenGL follow-up](2026-12-31-opengl-swap.md)
compares slot counts, fence placement and explicit waits.

Across the three display modes with effects enabled, current Vulkan
had **193 of 5,755 steps** off by more than 1 ms. Standard 1641 had
**194 of 5,757**. Both are about 3.4%. The corresponding counts were
760 of 5,757 (13.2%) on 177 wgpu and an estimated 989 of 5,757 (17.2%)
on 1698. These are counts across one run per mode. The difference of
one step between current and 1641 has no practical significance.

On current OpenGL the estimate was 143 of 5,757 (2.5%). The larger
spikes tell a different story. With effects, current OpenGL had 24
steps over 2 ms and Vulkan had two. With the still background OpenGL
had 23 and Vulkan had zero. OpenGL was faster in draws per second.
Vulkan was more consistent at the extreme end and its images were
slightly younger in each of the three modes.

The [capture summaries](2026-12-31-dense-gameplay.csv) cover the four
versions and three display modes. VSync was off and FPS was uncapped. The
177 Vulkan comparison uses Vulkan (wgpu), the reference players identified.
The others use the default native Vulkan renderer. The OpenGL comparison
uses native OpenGL on all four builds.

**Current** is the post-PR Windows executable that reports 0.6.1743,
`5400676b48`. The only later production change through `ebfd8b579`
affected DirectX. The other executables are v0.6.177 (`a02f65c23e`),
v0.6.1641 (`ecc93ee8e6`) and v0.6.1698 (`23f50ca8f0`) with the backported
clock trace. The CSV identifies each binary by SHA-256.

## How to read the tables

All columns except **Static p95** use the eight seconds with video and
animation. The static column uses the same dense chart under a still
background. Draws/s is the game's submission rate. Age and motion error
percentiles are in milliseconds. **Over 1 ms** counts irregular song
steps out of about 1,919 consecutive output intervals per run.

## Vulkan

| Build | Mode | Draws/s | Age | p95 | Static p95 | p99.9 | Over 1 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 177 wgpu | Windowed | 765 | 9.76 | 1.35 | 1.15 | 4.25 | 297 |
| 177 wgpu | Borderless | 772 | 9.79 | 1.23 | 1.17 | 1.99 | 235 |
| 177 wgpu | Exclusive | 764 | 9.77 | 1.22 | 1.17 | 2.09 | 228 |
| 1641 | Windowed | 1,069 | 9.32 | 0.88 | 0.64 | 1.44 | 54 |
| 1641 | Borderless | 987 | 9.57 | 1.02 | 0.71 | 1.47 | 115 |
| 1641 | Exclusive | 978 | 9.54 | 0.85 | 0.68 | 1.92 | 25 |
| 1698 | Windowed | 480 | 8.02 | 1.87 | 2.02 | 2.30 | 382 |
| 1698 | Borderless | 480 | 7.99 | 1.50 | 1.56 | 1.88 | 280 |
| 1698 | Exclusive | 480 | 8.02 | 1.52 | 1.58 | 1.94 | 327 |
| Current | Windowed | 1,066 | 9.35 | 0.92 | 0.63 | 1.68 | 61 |
| Current | Borderless | 968 | 9.53 | 0.90 | 0.73 | 1.48 | 41 |
| Current | Exclusive | 983 | 9.65 | 0.99 | 0.70 | 3.20 | 91 |

Windows reported composed copy on 177 wgpu, 1641 and current Vulkan.
These rows pair game frames to events within the draw. Version 1698
used hardware composed independent flip at about 480 draws/s. Its
age and motion columns use event order. The [separate probe](2026-12-31-vulkan-mailbox.md)
verified the every-other-draw pattern on that version under a lighter
load. In this workload 1698 still had the youngest images and the most
uneven scrolling at p95. Increasing a global offset would not correct
that variation.

Current Vulkan's only two steps over 2 ms in the main comparison were a
short–long pair near 2.29 s in Exclusive. The display kept updating on
time. Frame 9247 in `heavy-current-vk-e` took 1.133 ms in asset upload
and 1.203 ms waiting for the GPU. Its estimated image age rose from
9.69 ms to 12.89 ms, then dropped to 8.98 ms. This pair explains the
3.20 ms p99.9 for that run. A second exclusive run had p95 of 1.009 ms
and p99.9 of 1.780 ms with effects. No step in either section exceeded
2 ms on that repeat. The isolated pair is weak evidence for any
exclusive-mode regression.

## OpenGL

| Build | Mode | Draws/s | Age | p95 | Static p95 | p99.9 | Over 1 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 177 | Windowed | 886 | 9.66 | 1.11 | 1.05 | 1.87 | 152 |
| 177 | Borderless | 846 | 9.74 | 1.10 | 1.09 | 1.76 | 132 |
| 177 | Exclusive | 835 | 9.80 | 1.23 | 1.09 | 2.86 | 187 |
| 1641 | Windowed | 897 | 9.79 | 0.98 | 0.78 | 1.87 | 88 |
| 1641 | Borderless | 806 | 9.77 | 1.09 | 0.87 | 2.55 | 111 |
| 1641 | Exclusive | 799 | 9.75 | 0.90 | 0.88 | 1.54 | 70 |
| 1698 | Windowed | 1,214 | 9.90 | 0.77 | 0.75 | 2.88 | 37 |
| 1698 | Borderless | 1,099 | 10.06 | 0.89 | 0.96 | 6.27 | 66 |
| 1698 | Exclusive | 1,081 | 10.23 | 1.12 | 0.84 | 2.11 | 155 |
| Current | Windowed | 1,223 | 9.88 | 0.81 | 0.79 | 3.61 | 41 |
| Current | Borderless | 1,262 | 9.83 | 0.84 | 0.91 | 3.90 | 71 |
| Current | Exclusive | 1,260 | 9.85 | 0.78 | 0.73 | 2.01 | 31 |

OpenGL estimates use Windows event order because a driver thread may
submit after the draw returns. Count the spikes alongside the p95. Across
the three current modes and both sections there were 47 steps off by
more than 2 ms, including 22 over 3 ms. Of 26 long steps over 2 ms,
**21 included a present call longer than 2 ms** between successive
song samples. That counter times [the surface swap](../../crates/deadlib-render-backend-gl/src/scene.rs#L1608)
and is [recorded separately from GPU wait](../../crates/deadlib-render/src/opengl.rs#L555).
These observations identify a place to investigate. They cannot establish
whether the application, driver or compositor caused the wait.

For example, the windowed static run sampled 16620.899, 16621.827
and 16629.475 ms for three estimated outputs (frames 27913, 27914 and
27920 of `heavy-current-gl-w-full`). The song advanced by just 0.928 ms,
then 7.648 ms. Frame 27915 spent 4.017 ms in present. The same symptom
can occur with no video playing.

With video, current OpenGL also spent over 1 ms in the asset-upload
phase on 60, 37 and 62 draws in the three runs. Vulkan had 0, 0 and 10
such draws. An expensive upload may fall on an image that is never
displayed. The upload timing by itself cannot explain all the motion spikes.

In the 24 main runs Windows reported display gaps longer than 6.25 ms
only on OpenGL. There were three in the 177 Exclusive static section
and five in the 1698 borderless effects section. The 1698 borderless
p99.9 of 6.27 ms includes these irregular display intervals. Current
OpenGL had zero such gaps. Its large song steps occurred even at a
regular display cadence.

A repeat of current windowed OpenGL had 11 steps over 2 ms across the
two sections, versus 15 in the first run. Its p99.9 was 2.282 ms with
effects and 3.292 ms with the still background. Four of the six long
steps over 2 ms included a present call over 2 ms. The precise size
varies, but occasional large steps persisted.

As a historical check, windowed 1641 OpenGL Preview ran at 1,230
draws/s with effects and had an estimated p95 of 0.713 ms. Two steps
exceeded 3 ms. The long step had no present call over 2 ms. Standard
1641 OpenGL had no steps over 2 ms in the same windowed test. One
Preview capture is insufficient to date the onset of the newer stalls.

## Checking the workload

A separate screenshot check during gameplay showed the video frame
counter advancing and the foreground quads, holds and mines together.
That pilot timed out before producing a timing report. It is excluded.
All scored cases compiled 48 overlays. Builds with per-draw asset
data had a median 4,160 vertices in the effects interval and 3,968
in the static interval. The difference is 48 quads. Roughly 480
draws spent more than 100 µs in asset upload with effects, matching
the expected 480 video frames. Static intervals had essentially none.

Version 177 reports whole-run upload times and no per-draw asset data.
Its six runs each logged one video decoder pixel-pool exhaustion.
We can verify that the decoder ran, but cannot count the uploaded
frames or determine whether the warning affected motion. We left
per-draw upload metrics empty for that build.

The main table uses one complete capture per configuration. When a
capture stopped before song second 22 we increased its draw count and
reran it. The shorter traces are excluded. The rows with suffix
`-repeat` and the extra 1641 Preview case are follow-up checks.
The small sample of repeated runs limits what we can infer about
rare stalls or other hardware.

Song progression relative to the host clock changed by at most
0.035 ms in any eight-second section, comparing the median of the
last three one-second offsets to the median of the first three.
No run reported an audio underrun, clock fallback or sanity failure.
A constant audio offset cancels out in this comparison.

## What ran

This is the game's normal gameplay path with autoplay and a generated
stress chart. It uses no player songs or profiles. The 180 BPM chart has
one occupied row every 32nd note (24 rows/s), four jumps, two holds and
four mines per measure. A silent 48 kHz WAV drives the shared WASAPI
device clock. The scroll clock is RawAudio with 1× playback, a −8 ms global
offset and zero visual delay. All builds used the cel noteskin.

The chart repeats the same measure throughout. From beat 0 we played a
1280 × 720, 60 fps H.264 test pattern with 48 moving translucent Lua
quads. At beat 36 (12 s), the background switches to a still and the
foreground reaches zero opacity. We compared [2, 10) and [14, 22) seconds.
Each interval covers six measures and starts at the same point in the
note pattern. This excludes startup and the background switch. The
first interval always comes first, so this measures workload and time
in the song together. It cannot isolate decoding, texture upload and
foreground animation from one another.

The results come from Windows 11, a GTX 1650 SUPER with NVIDIA 610.88,
and a Xeon E5-2696 v4. The primary display ran at 1920 × 1080 and 240 Hz.
We used a 1600 × 900 client for windowed mode and native resolution for
both fullscreen settings. Keep the window unobscured. We raised just the
benchmark window without activation if another window covered it during
startup. The harness sampled client position during each capture. All
runs requested Mailbox, `Vsync=0` and `MaxFps=0`. The newer OpenGL
builds resolve that request to Immediate.

The [benchmark](../../scripts/benchmark_dense.py) records the setting
and the actual Windows presentation mode separately. Exclusive refers
to the game setting. A request by itself cannot establish direct scanout.
Windowed and fullscreen tests also differ in pixel count.

### Reading the results

- Motion error is the absolute difference between the song advance and
  the time between two successive displayed images. At 240 Hz, each
  eight-second sample has about 1,920 outputs. The nearest-rank p99.9
  is usually the second largest error. Use the event counts to judge
  frequency.
- Age is the median interval between the gameplay audio sample and the
  Windows display event. An older image shifts the whole chart. Irregular
  steps can produce stutter even with a stable average age.
- `draw` pairs one Windows event to each draw. `order` is an estimate
  for driver-thread events that can occur outside the game's draw.
  Both approaches include dropped events when matching. Only displayed
  images contribute to steps. See the [matching checks](2026-12-30-backend-sync.md#image-identification).
- Loading the Lua scene adds draws before the 256-frame warmup. We count
  them from consecutive game present IDs when available. For builds
  without these IDs we test the last possible consecutive event sequence
  in the capture. A shift one event earlier must violate causality.
  Multiple swapchains, missing events in the sequence or a present before
  draw start invalidate the estimate. The [separate Vulkan feedback experiment](2026-12-31-vulkan-mailbox.md)
  checked event order for 1698 Mailbox on a lighter chart. We did not
  add that probe to these runs.
- `long_steps_over_2ms` counts advances over 2 ms **larger** than the
  display interval. `long_with_present_over_2ms` checks for any present
  call over 2 ms between the two song samples, including dropped draws.
  `over_2ms` includes both short and long steps. The upload columns
  measure CPU time in the asset phase and flag output pairs where either
  endpoint had more than 100 µs in that phase.
- These short traces cannot measure light from the panel, physical input,
  sound at the speakers or long-term clock drift.

## Reproduction

Use the [archived build instructions](2026-12-30-display-drift.md#scope-and-reproduction)
with the clock trace patch on 177, 1641 and 1698 only. Use separate
release builds and matching assets. The new benchmark requires Python
3.10+, PresentMon 2.6.1 and FFmpeg with libx264 for generating the fixture.
This run used FFmpeg 7.1. Raw data stays under `target/audio-present`.

From the repository root in PowerShell, give each capture a fresh name.
Use `--exe` for the build under test. Adjust the frame count to reach
22 seconds of song time without running past the chart. The CSV records
the accepted frame counts and binary hashes. Example commands follow.

```powershell
$bench = "scripts/benchmark_dense.py"
$exe = "target/release/deadsync.exe"
python $bench vk-window --exe $exe --renderer Vulkan --display Windowed --frames 36000
python $bench gl-border --exe $exe --renderer OpenGL --display Borderless --frames 44000
python $bench vk-exclusive --exe $exe --renderer Vulkan --display Exclusive --frames 36000
python $bench vk-window gl-border vk-exclusive
python -m unittest discover -s scripts -p 'test_benchmark*.py'
```

For 177 specify `--renderer "Vulkan (wgpu)"` for the player's reference
path. For 1698 Vulkan, about 14,400 frames sufficed on this machine. A
report-only invocation reads the existing case names and writes
`target/audio-present/dense.csv` unless given `--output`.
