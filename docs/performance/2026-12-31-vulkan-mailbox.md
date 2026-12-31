# Vulkan Mailbox motion in 0.6.1698

**Keep the current standard swapchain on this evidence.** With VSync off,
the 1698 combination of modern presentation flags and three images
reproduced the reported uneven scrolling here. Changing the flags alone
restored smooth motion at high draw rates. Reducing the image count alone
also smoothed scrolling, but limited draws to the monitor's refresh rate.
The [standard policy](2026-12-18-vulkan-standard-swapchain.md) was already
restored before 0.6.1743.

## Controlled comparison

All [recorded cases](2026-12-31-vulkan-mailbox.csv) used one 1698 binary
with two submission slots, uncapped Mailbox and the same 12 seconds of
gameplay (song time 2 to 14 seconds). We tested both image counts with
and without the **pair** of swapchain flags for present ID 2 and present
timing (576 combined). The modern device features stayed enabled except
in the legacy control. The driver returned the requested image counts.
We repeated the six main cases in reverse order.

Motion error is the absolute difference between the song advance and
the elapsed time from one output to the next. The table shows both
runs, with p95 errors in milliseconds. Each method uses its own timestamps.

| Swapchain | Images | Draws/s | p95 error | Image identification |
| --- | ---: | ---: | ---: | --- |
| Flags on, no probe | 3 | 480 / 480 | 2.399 / 2.407 | Windows event order estimate |
| Flags on, feedback | 3 | 480 / 480 | 1.977 / 1.848 | Vulkan present ID |
| Flags on, no probe | 2 | 240 / 240 | unavailable / 0.410 | Windows event order estimate |
| Flags on, feedback | 2 | 240 / 240 | 0.302 / 0.275 | Vulkan present ID |
| Flags cleared | 3 | 1,355 / 1,346 | 0.627 / 0.654 | Windows event inside draw |
| Flags cleared | 2 | 1,345 / 1,346 | 0.640 / 0.653 | Windows event inside draw |
| Legacy control | 2 | 1,339 | 0.659 | Windows event inside draw |

On this driver the flags switched Windows from composed copy with GPU GDI
to hardware composed independent flip at **either** image count. With
flags on and two images, acquiring the next image took a median 3.33–3.37 ms
and the game submitted once per refresh. With three images the driver
reported output for every second draw during the two timed runs. Motion
varied substantially even though the longest output interval was 4.170 ms
or less. The experiment isolates the combined flags and image count.
It does not distinguish the effect of each individual flag.

In the two timed three-image runs, the Windows order estimate agreed with
the presence or absence of every driver output timestamp across 11,518
gameplay draws. The estimated p95 errors on these *same* captures were
1.989 and 1.856 ms. Of 207 and 249 song steps short by more than 1 ms,
179 and 233 respectively were immediately followed by a step long by
more than 1 ms. The two-image feedback runs had **one** step off by more
than 1 ms across 5,758 intervals.

The probe appears to change the magnitude. With three images, the
Windows order estimate counted 803 and 827 steps over 1 ms without
the probe, versus 413 and 498 with it. Use the plain runs to estimate
the old behavior and the timed runs to check which frames went out.

An extra three-image capture (`vk-id-m3c`) exercised the saved command
from setup to report. Its p95 error was 1.777 ms by ID and 1.780 ms by
order. It had 384 steps over 1 ms and zero disagreements across 5,760
draws. Across all three timed three-image runs, the driver measured
**1,288 of 8,636 steps (14.9%)** off by more than 1 ms.

Across all 14 cases the largest absolute change in song time relative
to the host clock was 0.0133 ms, comparing median offsets for the last
and first three seconds. There were no audio underruns, sanity failures
or clock fallbacks. This supports a visual pacing explanation on this
system. It cannot establish which path a player used, test input or
acoustic latency, or rule out a constant audio offset. The standard
Vulkan path in 1641 and the Preview path had different behavior.

## What the frame IDs tell us

The [earlier comparison](2026-12-30-backend-sync.md#vulkan) inferred the
selected images from Windows event order. DXGI events on a driver thread
can arrive outside the game's draw call. To test that inference the
[diagnostic patch](../../scripts/vulkan-feedback-1698.patch) forwards the
same present ID written to `frames.csv` into `VkPresentId2KHR`. It requests
queue-end and first-pixel-out timestamps with a zero target time. The
probe polls once per 16 submissions, buffers results and writes
`feedback.csv` at swapchain teardown.

A [first-pixel-out timestamp](https://docs.vulkan.org/refpages/latest/refpages/source/VkPresentStageFlagBitsEXT.html)
marks the start of output from the presentation engine. Only the driver
knows this stage here. We have no measurement of light from the monitor.
[A zero timestamp](https://docs.vulkan.org/refpages/latest/refpages/source/VkPastPresentationTimingEXT.html)
means the time was unavailable. The report checks for a record for every
gameplay ID in the window, including those with zero times. It calculates
intervals between positive output timestamps on the same stage and domain.
It never subtracts the stage-local timestamps from QPC or the queue clock.

In `vk-id-m3a` the driver reported the following three consecutive outputs.
The middle image moved the chart only 1.71 ms forward. The next advanced
it by 6.65 ms. Both output intervals were 4.17 ms.

| Present ID | Song time (ms) | Output since first row (ms) |
| ---: | ---: | ---: |
| 4547 | 3615.001 | 0.000 |
| 4549 | 3616.711 | 4.167 |
| 4551 | 3623.359 | 8.334 |

The game samples the song before it draws. In this example ID 4549 then
spent 2.396 ms acquiring an image and ID 4550 spent 2.822 ms in present.
The song kept progressing as those calls ran. An offset would shift all
three positions equally and leave both step sizes unchanged.

## Reproduction

The cases used the same Windows 11 machine as the [display timing runs](2026-12-30-display-drift.md#scope-and-reproduction),
with NVIDIA 610.88 on a GTX 1650 SUPER, a 1600 × 900 client at (168, 121)
on a 1920 × 1080 desktop at 240 Hz and shared 48 kHz WASAPI. We used the
silent 180 BPM chart, 1× autoplay, raw audio clock, −8 ms global offset
and zero visual delay. Keep the benchmark visible throughout. Here we
raised the benchmark window without activation if another window covered
it. Check Windows presentation mode and client position in the CSV.

Use a separate v0.6.1698 checkout at `23f50ca8f0`. Apply both patches there
and build with matching assets. For example, from that checkout in PowerShell
with the current tree at `C:/GitHub/deadsync` run

```powershell
git apply --unidiff-zero C:/GitHub/deadsync/scripts/present-clock-legacy.patch
git apply --unidiff-zero C:/GitHub/deadsync/scripts/vulkan-feedback-1698.patch
$env:CARGO_PROFILE_RELEASE_LTO = "off"
cargo build --locked --offline --release --bin deadsync
```

From the current tree use Python 3.10+ and the same PresentMon 2.6.1
console executable as the earlier runs. Point `$exe` at the patched build.
Use fresh names. Choose counts that reach 14 seconds of song time for
each case. The flags require the tag's modern Vulkan support. Feedback
also requires support for both requested stages.

```powershell
$exe = "target/audio-present/builds/1698-id-target/release/deadsync.exe"
$bench = "scripts/benchmark_vulkan_feedback.py"
python $bench timed3 --exe $exe --variant feedback --images 3 --frames 11000
python $bench timed2 --exe $exe --variant feedback --images 2 --frames 5600
python $bench clear2 --exe $exe --variant no-flags --images 2 --frames 34500
python $bench clear3 --exe $exe --variant no-flags --images 3 --frames 34500
python $bench plain3 --exe $exe --variant plain --images 3 --frames 11000
python $bench plain2 --exe $exe --variant plain --images 2 --frames 5600
python $bench legacy2 --exe $exe --variant legacy --images 2 --frames 34500
python $bench timed3 timed2 clear2 clear3 plain3 plain2 legacy2
python -m unittest discover -s scripts -p 'test_benchmark*.py'
```

The last report command reads the raw case directories and writes
`target/audio-present/vulkan-feedback.csv`. Use `--output` to change the
destination. The `vk_` columns come from driver feedback. The `order_`
columns use the [event-order checks](2026-12-30-backend-sync.md#image-identification).
A blank means the measurement was unavailable or its matching checks
failed. In particular a run at one draw per refresh can lack enough
evidence to eliminate a one-event shift. The driver results remain
independent of that check.
