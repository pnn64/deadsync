# Vulkan presentation and window placement

A 1920 × 1080 window on a 1920 × 1080 desktop exposed a repeatable
few-millisecond variation in Windows display events. On this three-monitor
setup, the game positioned the outer window at the origin. Its 1920-pixel
client area began eight pixels to the right, on account of the window
frame. Those last eight pixels extended onto a second monitor running at
144 Hz. The main monitor ran at 240 Hz. Moving **only the benchmark window**
eight pixels left let us compare the two placements.

## Testing the edge of the screen

A 240 Hz refresh interval is 4.167 ms. The gap error below is the absolute
difference between that interval and the time between two Windows display
events. The song step error uses the advance of the displayed images'
song timestamps instead. The last two columns measure the absolute
difference between the two advances and the number of display intervals
that deviated from 4.167 ms by more than 1 ms. All percentiles are in ms.

| Version | Client x | GPU wait | Draws/s | p95 gap error | p95 song step error | p95 motion error | Gaps off by >1 ms |
| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 0.6.177 wgpu | 8 | Default | 960 | 1.815 | 1.097 | 2.168 | 949 / 2879 |
| 0.6.177 wgpu | 0 | Default | 987 | 0.084 | 1.074 | 1.065 | 0 / 2878 |
| 0.6.1641 | 8 | Default | 1271 | 1.849 | 0.714 | 1.968 | 774 / 2878 |
| 0.6.1641 | 0 | Default | 1385 | 0.073 | 0.627 | 0.632 | 0 / 2878 |
| 0.6.1743 | 8 | On | 1249 | 1.798 | 0.694 | 2.034 | 954 / 2879 |
| 0.6.1743 | 0 | On | 1376 | 0.091 | 0.639 | 0.641 | 0 / 2878 |
| 0.6.1743 | 8 | Off | 1362 | 1.905 | 0.745 | 2.093 | 938 / 2879 |
| 0.6.1743 | 0 | Off | 1345 | 0.076 | 0.727 | 0.729 | 6 / 2871 |

The 0.6.1743 wait-on pair above uses the captures with position checks
every second. The overlapping run had 472 short–long pairs. Of 471
distances between consecutive pairs, 461 were exactly five images.
It had 22 images more than 2 ms away from the initial phase, compared
with zero after alignment. Across four aligned runs with the wait enabled,
there were 0, 0, 2 and 9 display intervals outside the 1 ms threshold.
One of those runs fell to 1,021 draws/s and had a larger p95 song step
error of 1.355 ms. The other three delivered 1,355 to 1,376 draws/s.
All four are included in the CSV.

The five-frame recurrence is consistent with the mixed-refresh desktop.
Five 240 Hz periods and three 144 Hz periods each take about 20.83 ms.
The CSV counts a short–long pair when a gap more than 1 ms short of
one refresh is immediately followed by one more than 1 ms long.
These pairs usually spanned about 8.33 ms combined. On this host the
overlap mostly affected the Windows timestamps. The song step error
remained much smaller. Without independent measurements of the panel,
we cannot tell which of those timestamp changes were visible on screen.

The [default position](../../crates/deadlib-window/src/display.rs)
uses the requested client dimensions to center the window.
The [Win32 window constructor](../../crates/deadlib-window/src/backend/win32/window.rs)
uses that origin for the outer window and adds the frame to its size.
At this resolution the outer origin was (0, 0) and the client origin
was (8, 31). No y position, size, device, refresh or game preference
was changed in the placement pairs. The left display ran at 75 Hz.

A practical mitigation for this setup is borderless at the native
resolution or a smaller window fully contained on one display.
This finding alone cannot account
for reports from players already on a single display or in fullscreen.

## Verifying the default position fix

The Windows build now measures the client offset on the hidden window
after creation, using the frame at the selected monitor's DPI. It centers
the client horizontally and keeps the top of the frame on screen so the
title bar remains accessible. A full-height window can still extend below
the display. Saved positions take precedence. In-game resolution changes
retain automatic centering only if the previous window was centered.

The [before and after captures](2026-12-30-window-centering.csv) used
the same 1920 × 1080 client, Vulkan Mailbox, VSync off, uncapped FPS and
32,000 draws per launch. The benchmark recorded the window's initial
position and checked it every second without moving it. Each row covers
seconds 2 through 14 of the same chart, excluding the endpoint.

| Build in launch order | Client origin | Irregular intervals (>1 ms) | p95 gap error (ms) | p95 motion error (ms) |
| --- | --- | ---: | ---: | ---: |
| Original | (8, 31) | 963 / 2,879 | 1.807 | 2.027 |
| Centered | (0, 31) | 0 / 2,879 | 0.077 | 0.668 |
| Centered | (0, 31) | 0 / 2,879 | 0.072 | 0.662 |
| Original | (8, 31) | 910 / 2,879 | 1.914 | 2.105 |

These four runs isolate the startup change. The borderless control
opened at (0, 0) and had zero irregular intervals. After adding support
for in-game resolution changes, the final build opened at (0, 31) in
windowed mode and (0, 0) in Exclusive. Neither run had a display interval
off by more than 1 ms. Their p95 gap errors were 0.075 and 0.081 ms
respectively. The CSV identifies each binary by its hash.
To repeat with each instrumented build, supply its path via `--exe`
and use a fresh label.

```powershell
python scripts/benchmark_drift.py startup --size 1920 1080 --observe-client --frames 32000
```

## Fullscreen and windowed control runs

| Version | Vulkan | Display setting | Policy | Median sample age (ms) | p95 motion error (ms) | Peak 100 ms shift (ms) |
| --- | --- | --- | --- | ---: | ---: | ---: |
| 0.6.177 | wgpu | Exclusive | Mailbox | 9.484 | 1.077 | 0.252 |
| 0.6.1641 | Native | Exclusive | Immediate | 9.098 | 0.594 | 0.222 |
| 0.6.1641 | Native | Exclusive | Mailbox | 9.057 | 0.619 | 0.194 |
| 0.6.1743 | Native | Borderless | Immediate | 9.136 | 0.678 | 0.327 |
| 0.6.1743 | Native | Borderless | Mailbox | 9.108 | 0.669 | 0.206 |
| 0.6.1743 | Native | Exclusive | Immediate | 9.090 | 0.638 | 0.160 |
| 0.6.1743 | Native | Exclusive | Mailbox | 9.090 | 0.650 | 0.201 |
| 0.6.1743 | Native | Windowed | Mailbox | 8.981 | 2.020 | 0.271 |

The Exclusive setting selected the intended 1920 × 1080 mode at 240 Hz.
All selected display events across these runs used
`Composed: Copy with GPU GDI`. [PresentMon's display mode definitions](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/README-ConsoleApplication.md)
describe that path as desktop composition. This comparison therefore
does not cover independent hardware flips or physical panel timing.

## Queue observations

The native Vulkan swapchain reported two requested images, two actual
images and two slots. On uncapped Mailbox the game normally waits for
the submitted GPU work after presenting. Immediate omits that wait.
The trace counts submitted IDs that have yet to be observed complete at
draw return. The Immediate observation can be stale by the time the
function returns. An image can also spend time in desktop composition
after the GPU work has completed. The counter alone cannot give the
number of images waiting to reach the panel.

On the current Exclusive Mailbox run, 15,766 of 15,766 draws had
zero unobserved completions at return. On Exclusive Immediate, 16,669 of
16,718 draws had one and 49 had two or more. The two median sample ages
were within 0.001 ms. A single 2.24 ms phase excursion in Immediate
occurred with one outstanding submission. On 0.6.1641 one Mailbox image
was 2.38 ms late and its GPU wait lasted 2.395 ms.

Holding Mailbox fixed, switching off the wait changed the queue counts
as expected. In the overlapping case, 342 draws reported two or more
outstanding submissions and the others reported one. The display interval
pattern persisted with either policy. The stronger predictor was placement.
This evidence does not justify changing the default GPU wait or global offset.

## Reproduction

The [run summary](2026-12-30-vulkan-window.csv),
[per-second series](2026-12-30-vulkan-window-seconds.csv) and
[images outside ±2 ms](2026-12-30-vulkan-window-outliers.csv) use the
[earlier display trace method](2026-12-30-display-drift.md).
All measurements used the same silent 180 BPM test chart, 1× autoplay,
`RawAudio`, shared WASAPI at 48 kHz, no FPS cap and VSync off.
Analyze the same 12 seconds of each capture from song second 2 up to 14.
The captures used the Info log level to record swapchain configuration.
These short runs measure timing variation. The earlier 50-second tests
give better evidence on accumulation over time.

Use the current instrumented release build with LTO off and the older
instrumented builds from the previous report. The initial runs used
the earlier 0.6.1743 instrumented binary. The placement tests on 0.6.1743
used a new build with an optional `vulkan_wait_after_present` flag limited
to uncapped Vulkan performance cases. Omitting it preserves the normal
policy. The requested override is recorded in `result.json` and checked
against the queue counters during analysis. Older builds omit this field.

```powershell
python scripts/benchmark_drift.py full --display Exclusive --frames 32000
python scripts/benchmark_drift.py border --display Borderless --mode immediate --frames 34000
python scripts/benchmark_drift.py edge --size 1920 1080 --client-x 8 --vulkan-wait --frames 32000
python scripts/benchmark_drift.py aligned --size 1920 1080 --client-x 0 --vulkan-wait --frames 32000
python scripts/benchmark_drift.py edge-free --size 1920 1080 --client-x 8 --no-vulkan-wait --frames 32000
python scripts/benchmark_drift.py aligned-free --size 1920 1080 --client-x 0 --no-vulkan-wait --frames 32000
python scripts/benchmark_drift.py full border edge aligned edge-free aligned-free --report-only
```

The position option addresses only the launched case's visible window.
It records the initial and adjusted client origins in `client.json` in
the case directory. Here the primary display spanned x = 0 through
1919 and its right neighbor began at x = 1920. Use the actual boundary
on another desktop. Fullscreen cases do not use the position option.

Native Mailbox and Immediate captured 32,000 and 34,000 draws respectively.
The 0.6.177 wgpu runs used 26,000. The script now checks the window
owner and client size before moving it, then samples its position once a
second. Earlier placement captures recorded the initial adjustment only.
The 0.6.177 comparisons above use the corrected size check. We excluded
traces targeting an auxiliary zero-size window, incomplete captures and
lead-in pilots. All 20 included runs had full draw-to-event coverage,
zero recorded audio clock fallbacks and zero audio underruns.
