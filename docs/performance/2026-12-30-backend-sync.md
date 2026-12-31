# Which changes can look like a sync shift with VSync off?

The [run data](2026-12-30-backend-sync.csv) separates three effects. A constant
change in the song clock can move the chart and judgments together. An older
image can make the chart look late even with an accurate clock. Uneven song
steps between displayed images can make scrolling look chunky even at a
steady 240 Hz. The strongest matches to the reported scale were the 1698 Vulkan path,
current DirectX Mailbox, and the earlier WASAPI correction. The standard
1641 Vulkan path did not reproduce a regression versus 177 wgpu on this
machine. “Current” in the original comparison means the local build after
PR #915 and the DirectX Mailbox and Win32 placement fixes, before the
[zero-timeout Mailbox follow-up](#directx-mailbox-follow-up).

Across 59 captures, the largest absolute change in song time relative to
the host clock was 0.045 ms for hardware renderers and 0.158 ms for
Software. In the directly matched traces the largest start-to-end display
phase change was 0.136 ms. No capture reported an audio underrun, clock
fallback or sanity failure. These are short Windows tests. All reported
times below are in milliseconds unless stated otherwise.

The [dense gameplay comparison](2026-12-31-dense-gameplay.md) repeats
Vulkan and OpenGL across three display modes with video, animated Lua
effects and a faster stream of notes. It also examines rare stalls.

## A clock change predates the renderer switch

The [December 1 WASAPI experiment](2026-12-01-wasapi-device-clock.md) compared
the game's clock to the Windows endpoint position at the same host timestamp.
The old clock led the endpoint by a median **5.801 ms** on the shared
`IAudioClient3` path. After `0bae94693c` the median was **0.008 ms**.
That experiment used the same endpoint name, 48 kHz sample rate, 128-frame
period and 280-frame buffer as these runs. The device clock reference comes
from [IAudioClock::GetPosition](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclock-getposition).

The change is absent in v0.6.177 and present in v0.6.1602 and later. This
matters for anyone comparing to 177 with the same offset. A clock running
ahead puts the chart further along at the same endpoint position. Correcting
that lead could make it look later even at identical visual latency.
The endpoint comparison cannot predict a particular player's acoustic offset.
These gameplay traces measure progression within each run. Subtracting the
first few seconds cancels any constant lead, so a flat trace cannot rule it out.

We can measure how evenly that clock progresses even without an external
reference. For Vulkan wgpu Mailbox, p95 variation in song advance relative
to host time fell from 0.672 ms in 177 to 0.024 ms in 1602. For native
Vulkan Mailbox it fell from 0.670 to 0.024 ms. Median image age changed
by just +0.105 and −0.029 ms respectively. The 1602 and 1641 standard
Vulkan runs were already very close. Later releases also changed input
handling, including delayed debounce in `576177d96d` before 1602. Autoplay
does not exercise the player's hardware input path.

## DirectX Mailbox

The current Windows implementation can draw to an offscreen texture while
the queue is full. It waits up to 1 ms when publishing that image
([scene_d3d.rs](../../crates/deadlib-render-backend-directx/src/scene_d3d.rs)).
A deferred attempt doesn't put a new image on screen. The next attempt
samples the song again. Alternating the number of attempts between
successful presents changes the age of the image that actually gets through.

Age is the median interval from gameplay sample to Windows display
event. Each row covers 12 seconds of the same chart.

| Build | Run | Draws/s | Age | p95 motion error | Steps off by >1 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0.6.177 | 1 | 240 | 7.209 | 0.682 | 6 / 2879 |
| 0.6.177 | 2 | 240 | 7.183 | 0.689 | 14 / 2879 |
| 0.6.1602 | 1 | 240 | 7.029 | 0.297 | 7 / 2879 |
| 0.6.1641 | 1 | 480 | 5.747 | 0.632 | 28 / 2879 |
| 0.6.1641 | 2 | 480 | 5.697 | 0.631 | 43 / 2878 |
| 0.6.1698 | 1 | 480 | 5.662 | 0.728 | 41 / 2878 |
| 0.6.1743 | 1 | 480 | 5.739 | 0.613 | 46 / 2879 |
| Current | 1 | 688 | 4.222 | 1.823 | 662 / 2877 |
| Current | 2 | 689 | 4.249 | 1.756 | 658 / 2879 |

Relative to the 1743 release, current Mailbox delivered images about
1.5 ms fresher at the median, while the fraction of uneven steps rose
from 1.6% to about 23% using the 1 ms threshold. This change came after
both 1641 and 1698, so it cannot explain reports from those builds.

All these runs used hardware-composed independent flip. The two current
runs spent about 4 ms from the DXGI event to display. In the first,
374 images followed one deferred draw and 2,501 followed two. Their
respective median ages were 5.659 and 4.139 ms. In the repeat those groups
had 375 and 2,505 images with medians of 5.691 and 4.181 ms. A switch between
these groups can move the chart by about **1.5 ms** in a single refresh.

For two successive images, let S be sample host time, M song time, P the
present event and D display time. The signed difference between the advance
of display time and the advance of song time is
`Δ(D − M) = Δ(P − S) + Δ(D − P) − Δ(M − S)`.
In the first current run the 95th percentiles of the three absolute changes
were 1.496, 0.465 and 0.023 ms respectively. These percentiles do not add.
The largest variation came before the present event.

### DirectX Mailbox follow-up

The renderer now checks the DXGI queue twice with zero timeout. A slot
available before recording allows a direct draw. If the slot becomes
available during recording, the renderer copies the newly rendered image
from the offscreen texture. Otherwise the next attempt samples the song
again and replaces that image. GPU slot retirement keeps its own deadline.

The [before and after captures](2026-12-30-directx-mailbox-poll.csv) used
the same 12-second window, uncapped at 240 Hz with VSync off. All displayed
events used hardware-composed independent flip without tearing. The test
window was temporarily raised without activation for all three runs.
Earlier probes with a covered window used composed flip and provided
insufficient display coverage. They are excluded. The renderer does not
change window stacking.

| Capture order | Draws/s | Shown/s | Median age (ms) | p95 age (ms) | p95 motion error (ms) | Steps off by >1 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Poll, first run | 2,216 | 240.0 | 3.987 | 4.229 | 0.405 | 3 / 2,879 |
| Previous 1 ms wait | 676 | 239.9 | 4.256 | 5.710 | 1.843 | 839 / 2,878 |
| Poll, repeat | 2,222 | 240.0 | 3.985 | 4.249 | 0.433 | 1 / 2,879 |

The p95 change in sample-to-present time between displayed images fell
from 1.514 ms to 0.073 and 0.103 ms. The tradeoff is more work when
uncapped. The two poll runs each rendered about nine scenes per displayed
image. None of the three runs recorded a display gap over 6.25 ms or an
audio underrun. One present in the repeat used the DXGI interval overlap
check described below.

For this comparison the old executable was the same binary as in the
“Current” rows above. The new one was built from `5400676b4` with the poll
change. Use the same reproduction commands below with `--renderer DirectX`
and `--mode mailbox`. The two builds used 17,100 and 46,600 measured
draws respectively. Allow extra draws on faster machines.

### DirectX Immediate

| Build | Events/s | Age | p95 motion error |
| --- | ---: | ---: | ---: |
| 0.6.177 | 910 | 1.027 | 0.528 |
| 0.6.1602 | 842 | 1.268 | 0.273 |
| 0.6.1641 | 1489 | 1.001 | 0.233 |
| 0.6.1698 | 1532 | 0.961 | 0.225 |
| 0.6.1743 | 1517 | 0.981 | 0.209 |
| Current | 1536 | 0.946 | 0.186 |

Windows reported independent flip with tearing allowed. The updates were
around 1 ms old on this machine. A count above 240/s describes changes
during scanout and should not be read as a count of complete images.
The 177 and 1602 builds used wgpu D3D12. Subsequent builds used native
D3D11.

## Vulkan

A saved renderer name can be misleading. In v0.6.1641 the old
`Vulkan (wgpu)` name selects the standard native implementation.
`Vulkan (Preview)` is a separate choice. Commit `695b2b1b9d` promoted that
path, which was the default Vulkan implementation in v0.6.1698.
Commit `f8a0b54721` restored the [standard swapchain policy](2026-12-18-vulkan-standard-swapchain.md)
before v0.6.1743.

Age is the median and error is p95 motion error, both in ms. The dagger
marks estimates based on driver event order, explained below. The table
uses the first capture of each case.

| Build | Renderer | Mailbox age | Mailbox p95 error | Immediate age | Immediate p95 error |
| --- | --- | ---: | ---: | ---: | ---: |
| 0.6.177 | Vulkan | 9.073 | 0.867 | 9.044 | 0.900 |
| 0.6.177 | Vulkan wgpu | 9.443 | 1.089 | 9.444 | 0.978 |
| 0.6.1602 | Vulkan | 9.044 | 0.606 | 9.039 | 0.598 |
| 0.6.1602 | Vulkan wgpu | 9.548 | 0.894 | 9.437 | 0.831 |
| 0.6.1641 | Vulkan | 9.072 | 0.624 | 9.081 | 0.606 |
| 0.6.1641 | Vulkan Preview † | 8.023 | 2.400 | 1.733 | 0.773 |
| 0.6.1698 | Vulkan † | 8.019 | 2.376 | 1.441 | 0.523 |
| 0.6.1743 | Vulkan | 9.205 | 0.886 | 9.056 | 0.603 |
| Current | Vulkan | 9.073 | 0.662 | 9.092 | 0.654 |

**Mailbox.** Standard Vulkan in 1641 and the current build both showed
images about 9.1 ms old. The p95 motion error was 0.62 ms in 1641,
0.89 ms in the 1743 release and 0.66 ms in the current build. The earlier
[50-second comparison](2026-12-30-display-drift.md) also found little
phase change. On this desktop we could not reproduce a regression versus
177 wgpu on that path.

The 1641 Preview and 1698 cases instead ran at about 480 draws/s and
240 Windows display events/s. In the first run for each, every second
present was displayed throughout the selected sequence. The ordered model
puts the p95 song step at 6.50 and 6.48 ms despite a 4.17 ms refresh period.
The 1698 run had 684 of 2,879 steps off by more than 1 ms.
Reversing the run order gave a p95 motion error of 2.429 ms in 1698
and 2.418 ms in 1641 Preview. The respective counts over 1 ms were
770 and 898 out of 2,879. Looking at the game trace alone, the first
1698 capture had two very different sequences. The 5th to 95th percentile
range of the song advance between even draws was 1.87–6.48 ms. Between
odd draws it was 3.90–4.43 ms. The less regular sequence started on
even draws in some captures and odd draws in others. In all four runs
the order estimate selected the less regular sequence.

The [Vulkan Mailbox follow-up](2026-12-31-vulkan-mailbox.md) checked
this estimate against per-image driver feedback on 1698. It reproduced
uneven song steps at a steady output cadence and tested the image count
and swapchain flags independently.

**Immediate.** Windows reported 1,723 updates/s with tearing allowed on
1698 and 240/s through composed copy on the current build. The difference
between 1.44 and 9.09 ms in the table compares a possible partial-screen
update with a composed image. The event-rate change is directly observable
and is independent of the order model. The same setting therefore does
not guarantee the same presentation path. Test in the player's actual
window mode before interpreting the difference as a fixed offset.

## OpenGL

Both age and motion error here are **order estimates**. Long gaps come
directly from the event stream and exceed 6.25 ms, or 1.5 refreshes.
The two counts are for Mailbox and Immediate respectively.

| Build | Renderer | Mailbox age | Mailbox p95 error | Immediate age | Immediate p95 error | Long gaps M / I |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 0.6.177 | OpenGL | 9.378 | 0.993 | 9.604 | 0.955 | 0 / 0 |
| 0.6.177 | OpenGL wgpu | 12.859 | 3.068 | 13.312 | 2.956 | 57 / 17 |
| 0.6.1602 | OpenGL | 9.382 | 0.773 | 9.654 | 0.697 | 0 / 0 |
| 0.6.1602 | OpenGL wgpu | 12.965 | 3.307 | 13.305 | 3.078 | 56 / 50 |
| 0.6.1641 | OpenGL | 9.407 | 0.759 | 9.622 | 0.664 | 0 / 0 |
| 0.6.1641 | OpenGL Preview | 10.038 | 0.931 | 9.684 | 0.708 | 1 / 0 |
| 0.6.1698 | OpenGL | 9.942 | 0.869 | 9.681 | 0.661 | 0 / 0 |
| 0.6.1743 | OpenGL | 9.911 | 0.812 | 9.906 | 0.800 | 0 / 0 |
| Current | OpenGL | 9.707 | 0.728 | 9.695 | 0.717 | 0 / 0 |

The current [OpenGL facade](../../crates/deadlib-render/src/opengl.rs)
reports Immediate for both policies with VSync off. Both captures here
used composed copy and were closely matched. On 177 and 1602, OpenGL
wgpu had more long gaps than native OpenGL. This result is specific to OpenGL
wgpu and should not be attributed to Vulkan wgpu.

## Software

CPU times below are measured through completion of the draw call. All
runs requested eight software threads with a 64-draw warmup. The older
single-threaded pilot on 177 spent most of the chart warming up, so
those pilot results are excluded. The renderer gained an eight-pixel
raster path in `0b784d82a4` after the 1743 release.

| Build | Draws/s | p50 sample to draw return | p95 sample to draw return |
| --- | ---: | ---: | ---: |
| 0.6.177 | 27.7 | 35.615 | 39.664 |
| 0.6.1602 | 46.9 | 20.886 | 23.607 |
| 0.6.1641 | 44.8 | 22.134 | 23.148 |
| 0.6.1698 | 45.5 | 21.811 | 22.949 |
| 0.6.1743 | 45.3 | 22.007 | 22.900 |
| Current | 327.3 | 2.844 | 3.447 |

## Reading the numbers

All times in the tables are milliseconds. These are Windows observations
on one GTX 1650 SUPER with NVIDIA 610.88 and a Xeon E5-2696 v4. Each case
uses song seconds [2, 14), autoplay, the same silent 180 BPM holds and jumps
at 1×, cel, `NoteScrollClock=RawAudio`, global offset −8 ms and visual delay
zero. VSync and the frame cap were off. The window was 1600 × 900 on a
1920 × 1080, 240 Hz display. New captures recorded the client position
without moving it. Earlier controls have empty position fields.
The [window placement comparison](2026-12-30-vulkan-window.md) covers the
separate problem of a full-size client crossing onto a 144 Hz display.

- **Age** is the interval from the host timestamp of the gameplay sample to
  the Windows display event. As a cross-check, `song_lag` interpolates the
  mapped song clock at the display event from the two surrounding samples
  and subtracts the song time in the image. No extrapolation is used.
- **Motion error** is the absolute difference between the song step and
  the Windows display interval for consecutive images. At steady speed this
  approximates how far a note moves relative to its expected travel. It
  does not measure rendered pixels. `RawAudio` uses the mapped song time
  [directly](../../crates/deadsync-gameplay/src/scroll_clock.rs).
- **Audio change** compares the median of the final three one-second medians
  of song time minus sample host time with the first three. `audio_step`
  measures variation in that difference between successive displayed images.
  Both are insensitive to the absolute start time of the song.
- **Shown** counts [PresentMon v1 events](https://github.com/GameTechDev/PresentMon/blob/v1.9.2/README.md#csv-columns)
  with `Dropped=0` and positive `msUntilDisplayed`. When tearing is allowed,
  multiple events can update parts of a single scan. Whole-refresh error
  counts are omitted for these runs. Windows event timing cannot establish
  physical scanout, light output, sound arrival or human judgment timing.

### Image identification

Direct matches require one event within each accepted draw and none missing.
Deferred attempts still contribute to the audio clock comparison. On current
builds the event must lie in the recorded present call. For DXGI, whose
API duration is also recorded, intersecting call intervals are counted
separately in `overlap_only`. This handles small differences between the
backend timer and the host clock read taken after draw return. This affected
two events in the first current DirectX Mailbox run and one in the repeat.

The OpenGL driver and the Vulkan path using DXGI can report events outside
the draw that produced them. For these runs direct age and motion fields
stay blank. The separate `order_*` columns test a hypothesis that the driver
preserves the order of presents. They align the complete sequence including
drops to the end of the draw trace. They require a single reported swap
chain, the same count seen in the controls (warmup plus measured draws
minus one), continuous QPC intervals matching `msBetweenPresents`, no
deferred draws, and no event before its draw began. Shifting the mapping
one place earlier must put at least one event before the corresponding
audio sample. `order_previous_too_early` gives that count for the whole trace.

In all 20 controls where both methods were available, median age and
p95 motion error matched at the precision recorded in the CSV.
These checks reduce the risk of a one-frame indexing error. They cannot
establish frame identity inside a driver. The ordered estimates use images
selected by song time, while independent cadence uses events in the draw
window. Their counts can differ at the boundaries. A capture with visible
frame IDs or high-speed video would test the model. The driver timing caveat
is described in [PresentMon's OpenGL and Vulkan notes](https://github.com/GameTechDev/PresentMon/blob/v1.9.2/README.md#analyzing-opengl-and-vulkan-applications).

## Reproducing the comparison

Use the [display timing instructions](2026-12-30-display-drift.md#scope-and-reproduction)
to build and instrument the older revisions. Each historical build used
its own assets and only the [clock trace patch](../../scripts/present-clock-legacy.patch)
for timing. The v0.6.1602 tag points to `568f4f6d2`, which still embeds
0.6.177. Use the build hash to distinguish it from v0.6.177 (`a02f65c23`).
The current executable reports 0.6.1743 and `3a0ee34bf4`. It includes
the trace and the client-centering changes subsequently committed through
`5400676b4`. Its binary hash distinguishes it from earlier instrumented
builds and the v0.6.1743 tag (`205f77c18`).

The CSV includes case names, build identities, frame counts, policies and
results. The new cases begin with `bs-`. The six `pm-` controls are the
same traces used in the earlier report. Each row represents one run.
Repeats have their own rows. For example, from the repository root on Windows
with [PresentMon 2.6.1](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/README-ConsoleApplication.md)
installed as in the earlier report, use fresh names and the executable
for the revision under test.

```powershell
python scripts/benchmark_drift.py dx-repeat --renderer DirectX --mode mailbox --frames 16800 --observe-client
python scripts/benchmark_drift.py vk-repeat --renderer Vulkan --mode immediate --frames 34000 --observe-client
python scripts/benchmark_drift.py gl-repeat --renderer OpenGL --mode mailbox --frames 34000 --observe-client
python scripts/benchmark_drift.py cpu-repeat --renderer Software --warmup 64 --software-threads 8 --frames 9800 --observe-client
python scripts/benchmark_drift.py dx-repeat vk-repeat gl-repeat cpu-repeat --report-only
python -m unittest discover -s scripts -p 'test_benchmark_drift.py'
```

Use `--exe` for archived builds. Adjust the frame count to cover the same
time window on the test machine. A count that works for a faster renderer
can outlast the chart on a slower one. The tool rejects an incomplete
window and writes reports under `target/audio-present`. For Software, run
one policy per build. Its framebuffer path has no Mailbox/Immediate choice
and yielded no PresentMon swap chain here.

### Other platforms

Only Windows was measured. On macOS, 177 and 1602 had native Metal and
Metal (wgpu), 1641 had native Metal and Metal (Preview), and 1698 promoted
the Preview path. The current [Metal facade](../../crates/deadlib-render/src/metal.rs)
uses demand acquisition with three drawables and passes the VSync flag
to the layer. The Windows DXGI measurements do not predict its timing.
Linux shares renderer code but uses different window, presentation and audio
paths. Compare actual displayed image timing on each platform before
applying a platform-wide offset or pacing change.
