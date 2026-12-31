# NVIDIA threaded optimization in Windows OpenGL

**Turning threading off reduced large motion errors in all four pairs,
at the cost of 21% fewer draws per second.** Keep the driver default
for general use. For players reporting occasional jumps on this OpenGL
path, a per-game test with threading off is worth trying. The results
give no reason to change audio offsets.

The [video upload follow-up](2026-12-31-opengl-video.md) tests a
renderer change under CPU pressure with the default driver settings.

## Four paired comparisons

Each setting covers 64 seconds of gameplay and 15,350 transitions
between displayed images. We confirmed the actual presenter on every
launch. See the [per-section data](2026-12-31-opengl-threading.csv).

| Measure | On, separate worker | Off, window thread |
| --- | ---: | ---: |
| Draws per second | 1,172 | 931 |
| Swaps over 2 ms | 53 / 74,980 | 10 / 59,561 |
| Swaps over 2 ms per 10,000 draws | 7.07 | 1.68 |
| Estimated motion errors >1 and ≤2 ms | 397 (2.59%) | 527 (3.43%) |
| Estimated motion errors over 2 ms | 72 (0.47%) | 13 (0.08%) |
| Estimated motion errors over 3 ms | 17 | 2 |
| Median estimated image age | 9.92 ms | 9.62 ms |
| Median display interval | 4.167 ms | 4.167 ms |
| Display intervals over 6.25 ms | 0 | 1 |

Medians in the table summarize eight section medians per setting.
Each matched section was 0.17–0.42 ms younger with threading off.
The change came before the Windows present event. The median time
from audio sample to event fell from 1.13 to 0.72 ms, while the
event-to-display median rose from 8.77 to 8.90 ms.

| Launch pair | Errors over 2 ms, on / off | Errors over 1 ms, on / off |
| --- | ---: | ---: |
| A | 16 / 11 | 126 / 218 |
| B | 24 / 0 | 109 / 146 |
| D | 15 / 1 | 121 / 74 |
| F | 17 / 1 | 113 / 102 |

The count above 1 ms includes the larger errors. It varied by scene and launch. With effects, the
counts were 298 on and 414 off. With the still background, they were
171 on and 126 off. The ten slow swaps with threading off all came
from pair A, including the worst individual swap at 5.29 ms.
The observations come from four pairs on one PC. Adjacent errors can
be related when one image is late and the next catches up.

## What this tells us about sync

- The [elevated trace](2026-12-31-opengl-wakeups.md) identified the
  worker that woke the game. Here the number of swaps with a
  `UserRequest` wait fell from 21,972 to zero with threading off.
  With threading on, 32 of 37 unusually large forward steps coincided
  with a game present call over 2 ms between the two samples.
  With threading off, three of six did. These counts use signed
  forward errors over 2 ms and the game's enclosing `present_us`.
- We compared median display time minus song time in each 100 ms
  song window with its eight-second section median. The largest
  absolute shift was 0.434 ms on and 0.482 ms off. In each section
  the change in the audio clock relative to host time was under
  0.01 ms in magnitude. No audio underruns, clock fallbacks or
  sanity failures were recorded. The evidence supports short motion
  irregularities on this machine. We did not reproduce sustained
  multi-millisecond drift in these windows.
- All 252 sampled checks in the paired sections found the game in
  the foreground with all nine client points visible. Windows reported
  composed copy with GPU GDI throughout. The extra draws did not
  change the monitor's 240 Hz output cadence.

## Default driver behavior

Both validated default launches used the separate worker. We kept these
runs out of the paired comparison. The first (`auto-a`) recorded 48
estimated motion errors over 2 ms and 16 long display gaps, all of the
gaps during the still section. Analysis of another capture ran alongside
part of this test. The repeat (`auto-c`) recorded 11 errors over 2 ms
and no long gaps. These observations cannot establish the cause of the
gaps or a separate effect of the automatic setting.

We excluded an intervening default launch (`auto-b`) because a swap
started 8.3 µs before its reconstructed draw start at song time 24.39 s.
The validation covers the full trace even outside the scored sections.

## Method and limits

We ran the [Windows schedule probe](2026-12-31-opengl-schedule.md#reproduction)
at `ebfd8b5792` on a GTX 1650 SUPER, NVIDIA 610.88, Xeon E5-2696 v4
and Windows 11. The 1600 × 900 client ran on a 240 Hz monitor.
**VSync was off and FPS uncapped throughout.** OpenGL resolved Mailbox to
Immediate and the WGL readback was zero. All cases used the
[dense chart](2026-12-31-dense-gameplay.md#what-ran) at 1× with WASAPI.
We measured 8 seconds of video and Lua effects and 8 seconds with a
still background per launch.

For each forced setting we used the same uniquely named copy of the
benchmark executable and a temporary application profile. We set only
[`OGL_THREAD_CONTROL`](https://github.com/NVIDIA/nvapi/blob/main/NvApiDriverSettings.h)
through [NVAPI driver settings](https://docs.nvidia.com/nvapi/group__drsapi.html),
read it back before and after the game, then deleted the profile.
The default runs used the original executable name and no override.
We checked the global and original application settings after cleanup.

Pairs A and D ran on then off. B and F ran off then on. We discarded
pair C and repeated its order in F. In C's on run two raw swap starts
preceded the game's reconstructed draw starts by 0.146 and 0.156 ms,
one during the static section. We retained the original validation
thresholds and excluded both sides of that pair. The initial rerun
(E) lacked the graphics recorder because of a launcher error. We fixed
the launcher and restarted the pair with both recorders.

The [reporter](../../scripts/benchmark_opengl_threading.py) combines raw
swap timestamps, the [per-process graphics trace](2026-12-31-opengl-worker.md)
and PresentMon 2.6.1 without GPU tracking or kernel stack collection.
It checks submission order, swap boundaries, graphics event order,
semaphore lifetimes and the window and presenting thread IDs. PresentMon
omits the first startup present. Every later timestamp, including dropped
presents, had to lie between the signal (230) and blit (166) of its own
submission. Window-thread timestamps also had to fall inside the swap.

Image age is the time from the game's audio sample to the Windows display
timestamp. Motion error is the absolute difference between the song
advance and the display interval for consecutive shown images. We use
the [event-order estimate](2026-12-30-backend-sync.md#image-identification).
The driver events help confirm ordering, but there is no optical
measurement of the pixels or audio output. These runs cannot identify a
version regression or establish behavior on other drivers or backends.

## Reproduction

Build the [schedule probe](2026-12-31-opengl-schedule.md#reproduction)
and [graphics recorder](2026-12-31-opengl-worker.md#reproduction).
Keep the benchmark in the foreground. Use the same binary and a fresh
case name for each launch. In the example, `$exe` points to the probe.

```powershell
$bench = "scripts/benchmark_opengl_threading.py"
python $bench reference --exe $exe --threading auto
```

For the forced cases, make a uniquely named copy beside the executable.
In NVIDIA Control Panel, use Program Settings for that copy only.
Run the matching command after applying each setting. The flag records
the setting and checks the actual presenter. It never writes a profile.

```powershell
$probe = Join-Path (Split-Path $exe) "ds_opengl_benchmark.exe"
[System.IO.File]::Copy($exe, $probe, $false)
# With threaded optimization on for the copy
python $bench on-a --exe $probe --threading on
# With threaded optimization off for the copy
python $bench off-a --exe $probe --threading off
python $bench on-a off-a --output target/audio-present/comparison.csv
python -m unittest discover -s scripts -p 'test_benchmark*.py'
```

Reverse the order for the next pair. Remove the temporary application
profile after testing. Regenerate the combined CSV from completed case directories
without any further driver changes.
