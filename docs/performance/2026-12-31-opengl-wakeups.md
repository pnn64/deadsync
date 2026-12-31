# What woke the OpenGL render thread on Windows?

**NVIDIA's OpenGL presentation worker signaled the game's longest wait
in all 44 swaps over 2 ms.** The extra time accumulated mostly before
the signal. After the last confirmed signal, the game resumed in a
median 21.2 µs in slow swaps and 21.7 µs in comparable shorter swaps.
This gives us little reason to raise the game's thread priority or
adjust its audio offset.

## Where the time went

We recorded 14,564 swaps with **VSync off and no FPS cap**. Of these,
13 of 7,471 exceeded 2 ms during effects and 31 of 7,093 did so over
a still background. The longest took 4.8744 ms. To compare like waits,
we selected the 5,878 of 14,520 shorter calls whose longest time off CPU
also paired an OpenGL wait with a signal from the presentation worker.

| Mean time per matched swap | ≤2 ms (5,878) | >2 ms (44) | Difference |
| --- | ---: | ---: | ---: |
| Entire swap | 0.960 ms | 2.411 ms | +1.451 ms |
| Waiting for an earlier signal, if any | 0.013 ms | 0.289 ms | +0.276 ms |
| Final confirmed wait up to the present event | 0.434 ms | 0.794 ms | +0.360 ms |
| Rest of that wait until the worker signals | 0.370 ms | 1.110 ms | +0.740 ms |
| **Total waiting for worker signals** | **0.817 ms** | **2.193 ms** | **+1.376 ms** |
| Time from those signals to running again, summed | 0.031 ms | 0.051 ms | +0.020 ms |

Two signals occurred in 34 of 44 slow swaps and 662 of 5,878 matched
shorter swaps. The first wait contributes zero in single-signal calls.
The final wait starts after the present in nine shorter calls, so we
count only the overlap. Other context switches and time on CPU account
for the remainder of each swap.

All 78 confirmed signals in slow swaps fell **after a DxgKrnl present
(184) and before the next semaphore stop (90)**. The median time from
the last signal to that stop was 28.6 µs. This explains the close timing
seen in the [earlier worker runs](2026-12-31-opengl-worker.md).
The stop by itself cannot tell us when the game became runnable.

## What held up the worker?

During the final wait after the present, the worker was off CPU for an
average 0.747 ms in slow swaps and 0.180 ms in the comparison group.
That difference overlaps 0.567 ms of the 0.740 ms increase in this
part of the wait. Every such off-CPU interval had a switch-in stack
through `nvoglv64.dll`, [`GetSystemTimes`](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getsystemtimes)
and `NtQuerySystemInformation`.

The same stack appeared in 5,871 of 5,878 shorter swaps. Duration was
more informative. Worker time off CPU in this part of the wait totaled
at least 1 ms in **10 of 44** slow swaps and **2 of 5,878** shorter ones.
In seven slow swaps, at least 1 ms accumulated before Windows marked
the worker ready, even excluding its subsequent wait to run.
This is time off CPU observed at that stack. It does not measure the
cost of the API, identify the underlying kernel operation, or explain
every stall.

These elevated captures used unchanged driver settings and contain no
PresentMon display events, so they cannot establish image age or
player-visible drift. The [threaded optimization comparison](2026-12-31-opengl-threading.md)
measures display cadence with lighter tracing and verifies the presenting
thread in each launch.

## How we matched the traces

- We used the [schedule probe](2026-12-31-opengl-schedule.md#reproduction)
  at `ebfd8b5792`, the [worker recorder](2026-12-31-opengl-worker.md#reproduction)
  and the [dense chart](2026-12-31-dense-gameplay.md#what-ran) on Windows 11,
  Xeon E5-2696 v4, GTX 1650 SUPER, driver 610.88. Both launches requested
  `Vsync=0`, `MaxFps=0` and Mailbox. OpenGL resolved to Immediate and
  reported WGL swap interval 0. The 1600 × 900 client ran on a 240 Hz display.
- In the first capture (`glwake-01`), kernel tracing was active at launch.
  The window thread issued the presents itself. Three of 13,523 scored
  swaps exceeded 2 ms. We excluded this run from the worker analysis.
  Startup and tracing differed between runs, so the counts cannot
  establish the benefit of either threading mode.
- In `glwake-02` we began the elevated kernel recording after confirming a
  separate presenter. Only the recorder ran elevated. A single worker
  issued all 41,297 presents including startup. We scored song seconds
  [2, 10) and [14, 22) of the 40,800 measured frames. All 32 visibility
  checks in those windows found the client in front with all nine points
  visible. There were no reported audio underruns or lost trace events
  or buffers. System-wide stack collection can affect scheduling and FPS.
- The kernel session used `xperf -on CSWITCH+DISPATCHER+LOADER -stackwalk CSwitch+ReadyThread`
  with `-ClockType PerfCounter`. We joined raw 10 MHz QPC timestamps
  to the swap intervals. Off-CPU intervals reconstructed from
  [`CSwitch`](https://learn.microsoft.com/en-us/windows/win32/etw/cswitch)
  matched the game's switch count in every scored swap.
- We matched [`StackWalk`](https://learn.microsoft.com/en-us/windows/win32/etw/stackwalk-event)
  by event time, CPU, process and thread. The window thread resumed
  through `opengl32.dll → nvoglv64.dll → WaitForSingleObjectEx → NtWaitForSingleObject`.
  A confirmed signal required a [`ReadyThread`](https://learn.microsoft.com/en-us/windows/win32/etw/readythread)
  for that window thread with flags zero, the worker running on the
  issuing CPU and its stack showing `nvoglv64.dll → SetEvent → NtSetEvent`.
  We checked Windows exports and function ranges against the local
  `KernelBase.dll` and `ntdll.dll` build 10.0.26100.8328.

## Data

The [44 slow swaps](2026-12-31-opengl-wakeups.csv) and
[section totals](2026-12-31-opengl-wakeups-summary.csv) use milliseconds.
In the totals, `swaps` counts all calls in each group. Timings use only
`matched` calls. Divide totals by that count for the table above.

- `pending_ms` sums switch-out to ready for confirmed waits.
  `dispatch_ms` sums ready to switch-in. `pending_worker_off_ms` overlaps
  the worker's time off CPU with those pending waits.
- `prior_signal_wait_ms`, `final_pre_ms` and `final_post_ms` split pending
  time at the last confirmed wait and its preceding present.
  `final_dispatch_ms` and `final_to_stop_ms` start at the last signal
  and end at the game's switch-in and the semaphore stop, respectively.
- `final_post_off_ms` measures worker time off CPU within `final_post_ms`.
  `gst` denotes the `GetSystemTimes` stack. `final_post_gst_ready_ms`
  includes only the portion before a corresponding worker ready event.
  Gaps without a ready event contribute zero to that last field.

Raw system-wide traces and machine-specific address mappings stay local
under `target/audio-present/`. They can contain unrelated process data.
