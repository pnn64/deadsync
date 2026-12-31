# OpenGL presentation worker on Windows (VSync off, uncapped)

**The long swaps ended at a familiar point in the graphics worker's
event sequence.** In 45 of 49 slow swaps, the game returned within
50 µs of the worker's previous semaphore stop event. The same timing
was common in short swaps that included a context switch. The main
difference was how long it took to reach that event.

Windows denied access to the kernel scheduler trace in these runs. We could observe
thread activity and graphics events in the game process. We could
not see the operating system's record of which thread readied the
render thread, or the wait stack. A semaphore stop event alone cannot
prove what woke the game. The [elevated follow-up](2026-12-31-opengl-wakeups.md)
records the worker signaling the game before the semaphore stop.

## Results

All five scored runs used the [Windows schedule probe](2026-12-31-opengl-schedule.md)
at `ebfd8b5792` and the [dense chart](2026-12-31-dense-gameplay.md#what-ran).
The driver reported **WGL swap interval 0**. Each run requested
`Vsync=0`, `MaxFps=0` and Mailbox, resolved to Immediate. Each row
combines eight seconds of effects and eight seconds over a still
background. [Per-section data](2026-12-31-opengl-worker.csv) includes
the runs with no slow calls.

| Case | Swaps | Over 2 ms | Returned within 50 µs of stop | Both cycle counts unchanged for ≥1 ms |
| --- | ---: | ---: | ---: | ---: |
| `cycles-b` | 19,139 | 7 | 6 | 6 |
| `control-b` | 17,711 | 18 | 16 | — |
| `cycles-c` | 19,468 | 0 | 0 | 0 |
| `control-c` | 20,271 | 12 | 11 | — |
| `cycles-d` | 19,157 | 12 | 12 | 6 |

The final two columns count only swaps over 2 ms. A dash means
cycle sampling was off. We chose the 50 µs window after examining
the pilot. Treat it as a description of timing on this machine.

All 49 slow swaps included a render-thread context switch.
The worker logged a semaphore stop in the last 50 µs of 91.8% of
these calls. The rate was 34.0% across all shorter calls, but
**90.5% among the 32,127 shorter calls with a context switch**.
The second comparison helps distinguish ordinary waiting from a
rare stall.

In steady state, the worker issued a present and then logged the
stop event for the previous semaphore. We intersected these intervals
with each swap. Some calls spanned two intervals. Across slow swaps
they covered 120.95 of 152.12 ms (79.5%). Across the shorter swaps
with a context switch, the corresponding figure was 39.8%.
The average time inside those intervals was 2.47 ms per slow call
and 0.22 ms per shorter call with a switch. That accounts for about
88% of the difference in mean swap duration between these groups.
This does not establish why the interval lengthened.

The three sampled runs had 19 slow swaps. During the intervals above,
we saw both thread cycle counters stay unchanged across consecutive
samples in 16 of those calls. In 12 the unchanged readings spanned
at least 1 ms. The median polling interval was 0.58 ms. Sparse samples
can miss a short wait. No one thread appears to spend the entire
delay doing CPU work. This agrees with the earlier GPU timings, which
showed short draws even when the swap took several milliseconds.

## How to interpret the trace

- The [ETW recorder](../../scripts/opengl_worker_trace.cpp) filters
  `Microsoft-Windows-DxgKrnl` events to the game PID. It records
  the emitting thread ID, QPC tick, event ID and a local sequence
  number for each semaphore lifetime. The window owner comes from
  `GetWindowThreadProcessId`. All five runs had a single thread
  emitting these events, distinct from the window thread.
- The [reporter](../../scripts/benchmark_opengl_worker.py) requires
  a complete trace with no reported loss. The observed sequence was
  semaphore start (88), signal (230), blit (166) and present (184),
  followed in steady state by the earlier object's stop (90).
  It checks the sequence and matches starts and stops by lifetime,
  allowing either order for the two remaining objects at teardown.
  Other drivers may use different events.
- At the end of every slow call, the latest semaphore stop was two
  submission ordinals behind the game. This does not measure images
  queued for display. We used no PresentMon recording for these
  tests and cannot infer image age from the worker trace.
- The sampled runs also read [per-thread cycle counts](https://learn.microsoft.com/en-us/windows/win32/api/realtimeapiset/nf-realtimeapiset-querythreadcycletime)
  for the window and presenting threads. The reporter measures elapsed
  time between unchanged readings using QPC. It excludes the time
  spent taking the readings and never converts cycles to milliseconds.
- The 1600 × 900 client was visible at all nine test points on every
  half-second check in the scored intervals (160 checks). It did **not**
  have keyboard focus. We raised just the test window without activation
  during startup when covered. Treat this as a test of the worker
  sequence on this Windows 11 / GTX 1650 SUPER system. The
  [foreground data](2026-12-31-opengl-schedule.md#three-foreground-runs-at-240-hz)
  independently confirms stalls under normal display cadence.
- The table uses the five runs with matched object lifetimes and
  sampled visibility. We excluded an initial pilot, a covered control
  with the earlier recorder and a timed-out cycle capture. A separate
  command-line verification run was covered at a spot check and is
  excluded too. Its 15 slow swaps all returned within 50 µs of a stop.

## Reproduction

Build the [schedule probe](2026-12-31-opengl-schedule.md#reproduction)
at the same revision. Compile the additional recorder from an x64
Visual Studio Developer PowerShell in the repository root.
Use a fresh name per capture. The example uses the executable location
from the schedule build instructions.

```powershell
$base = Join-Path $PWD "target/audio-present"
$exe = Join-Path $base "builds/schedule-target/release/deadsync.exe"
cl /nologo /W4 /WX /EHsc /std:c++17 /O2 "/Fo$base/glworker.obj" "/Fe:$base/glworker.exe" scripts/opengl_worker_trace.cpp
$bench = "scripts/benchmark_opengl_worker.py"
python $bench worker-control --exe $exe --frames 39900
python $bench worker-sampled --exe $exe --frames 39900 --cycles
python $bench worker-control worker-sampled --output "$base/worker.csv"
python -m unittest discover -s scripts -p 'test_benchmark*.py'
```

The standard command checks client position and leaves window
ordering alone. Keep the game visible. The optional `focus.csv`
files used in this experiment add half-second observations of host
time in nanoseconds, foreground status and visible point count.
Those fields remain blank without the separate observations.

The [follow-up analysis](2026-12-31-opengl-wakeups.md#how-we-matched-the-traces)
correlates kernel `CSwitch` and `ReadyThread` stacks with the swap
timestamps. Keep the game's timing offsets unchanged.
