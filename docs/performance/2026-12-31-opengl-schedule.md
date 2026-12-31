# Windows OpenGL swap waits (VSync off, uncapped)

**The long swaps look like render-thread waits.** Every scored swap
over 2 ms included at least one context switch. The GPU draw timers
we recovered for those frames were much shorter. Keep the
two-slot default. The data does not identify the object or driver
operation that woke the render thread.

Every completed run requested `Vsync=0`, `MaxFps=0` and Mailbox. The
game resolved this to Immediate. The probe read **swap interval 0**
from `wglGetSwapIntervalEXT` after the first successful swap in each run.
The 240 Hz figure below refers to the monitor. The game submitted
roughly 940 to 1,275 draws/s in the foreground tests.

## Three foreground runs at 240 Hz

Using the [same dense chart](2026-12-31-dense-gameplay.md#what-ran),
each case covers eight seconds of effects and eight of a still
background. The table shows counts across both sections.

| Case | Draws | Swaps >2 ms | Swaps >3 ms | Swaps >2 ms with a context switch | Estimated motion errors >2 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| `dispatch-c` | 19,870 | 9 | 6 | 9 | 12 |
| `visible-timer` | 16,943 | 21 | 8 | 21 | 15 |
| `visible-control` | 15,693 | 21 | 9 | 21 | 14 |

- **Thread scheduling.** Windows recorded a context switch and the
  `UserRequest` wait category in all 51 slow swaps. The category
  also appeared in 18,493 of 52,455 shorter swaps. This is a general
  Windows wait classification. It says nothing about player input.
  No slow swap reported the `WrPreempted` bit. The per-section median
  thread cycle count for slow swaps ranged from 144,468 to 180,998,
  compared with 109,035 to 128,961 for shorter swaps.
- **GPU work.** For each slow swap, we checked the Windows present events
  inside the call plus one immediately before and after it, including
  dropped events. The largest nearby `msGPUActive` was 1.277 ms and
  the largest `msUntilRenderComplete` was 0.974 ms. Neither measurement
  represents the depth of the driver queue. In `visible-timer` the
  renderer also returned a GPU draw timer for 17 of the 21 slow swaps.
  The maximum was 0.222 ms. The timer excludes the swap itself.
- **Visible timing.** An estimated 41 of 11,511 displayed steps differed
  from elapsed display time by over 2 ms. Of the 21 unusually large
  advances, 20 spanned a slow swap. This is consistent with the earlier
  [swap policy comparison](2026-12-31-opengl-swap.md). The largest
  measured change in song time relative to the host clock over an
  eight-second section was 0.0064 ms.

For these three runs the median display interval was about 4.167 ms.
The benchmark was in the foreground at every half-second sample in
the measured sections. Eight of nine sampled window points belonged
to the game. This check cannot prove continuous or full visibility.
The last two launches raised only the test window without activation
during startup. No display or driver settings were changed.

## Evidence and limits

The [per-section CSV](2026-12-31-opengl-schedule.csv) retains all
completed full cases, with the prefix `glsched-`. Direct swap durations
use the probe's QPC timestamps. The game's enclosing `present_us`
includes a small amount of profiling overhead. The motion estimates
use that enclosing interval for the long-step overlap check, alongside
the [event order checks](2026-12-30-backend-sync.md#image-identification).

Two other traces, `dispatch-b` and `timer-a`, had median output
intervals around 13.34 ms. We observed the latter window fully covered
at one check. The first had no visibility samples. We excluded both
from the 240 Hz comparison. Their raw swap data still shows context
switches during all 23 slow calls. Their motion estimates should not
be used to judge 240 Hz gameplay.

The two runs without PresentMon, `bare-a` and `bare-repeat`, had 12
and seven slow swaps respectively. All 19 included a context switch.
The latter enabled GPU draw timers. All seven results were available,
with a maximum of 0.2141 ms. The two game-only runs supply no display
measurements.

Two launches (`dispatch-a` and `bare-timer`) timed out without a
completed game report. The first continued to emit Windows events.
The cause of the timeouts is unknown. A separate 5,500-draw pilot
verified the probe during the song lead-in. These three launches have
no scored rows.

The [probe](../../scripts/opengl-schedule-experiment.patch) uses Windows
[thread profiling](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-enablethreadprofiling)
on the calling thread only. It samples
[dispatch counters](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-performance_data)
on either side of the swap and writes the buffered results at teardown.
We use differences in switch and cycle counts and decode the
[wait reason bits](https://learn.microsoft.com/en-us/dotnet/api/microsoft.windows.eventtracing.cpu.kernelwaitreason?view=trace-processor-dotnet-1.0).
A switch count does not measure time asleep. The cycle count stays in
cycles. The probe records neither the driver's worker threads nor the
call stack of the wait.

The reporter checks submission sequence, alternating slot IDs, swap
interval and timestamps inside each draw. With `--elapsed` it reads
the existing `GL_TIME_ELAPSED` query on the next reuse of the slot
two submissions later. Missing results are excluded. [PresentMon](https://github.com/GameTechDev/PresentMon)
has limited information for the OpenGL `Other` runtime. GPU readings
around a swap are timing evidence only. They cannot rule out delays
elsewhere in the graphics pipeline.

The [presentation worker follow-up](2026-12-31-opengl-worker.md)
compares graphics events and thread activity during these waits.
The [elevated scheduler capture](2026-12-31-opengl-wakeups.md)
identifies which thread woke the game in a later run.
A second GPU and driver combination would help test how widely
these results apply.

## Reproduction

Use the [same Windows build and fixture prerequisites](2026-12-31-opengl-swap.md#reproduction).
Apply only the schedule patch to a clean worktree. Keep matching assets
beside the executable. Run from the repository root in PowerShell.

```powershell
$base = Join-Path $PWD "target/audio-present/builds"
$src = Join-Path $base "schedule-src"
$out = Join-Path $base "schedule-target"
$patch = Join-Path $PWD "scripts/opengl-schedule-experiment.patch"
git worktree add --detach $src ebfd8b5792
git -C $src apply --unidiff-zero $patch
$env:CARGO_PROFILE_RELEASE_LTO = "off"
cargo build --manifest-path "$src/Cargo.toml" --locked --offline --release --target-dir $out --bin deadsync
$exe = Join-Path $out "release/deadsync.exe"
$bench = "scripts/benchmark_opengl_schedule.py"
python $bench gpu-a --exe $exe --frames 40100
python $bench gpu-timer --exe $exe --frames 40100 --elapsed
python $bench game-a --exe $exe --frames 40600 --game-only
python $bench gpu-a gpu-timer game-a --output "$base/schedule.csv"
python -m unittest discover -s scripts -p 'test_benchmark*.py'
```

Keep the client visible on the intended monitor and verify display
cadence before comparing motion. Choose new names for captures. The
[reporter](../../scripts/benchmark_opengl_schedule.py) reads existing
case directories when invoked without `--exe`. Missing GPU and display readings
are left blank.
