# OpenGL swap stalls in uncapped gameplay (VSync off)

**Keep the two-slot default.** One slot removed the slow swaps but
introduced long waits to reuse the slot. Three slots had similar
throughput and almost the same rate of motion errors above 2 ms.
The other changes either cost throughput or still showed stalls.

## Where the time went

Across five control runs, the game spent more than 2 ms in
`SwapBuffers` **56 times in 80 measured seconds**. Of these calls,
31 exceeded 3 ms. All 56 were followed by a gap of over 2 ms between
the song sample for that draw and the next sample. In 52 cases a
gap of over 2 ms between consecutive Windows present events overlapped
the slow call. This check uses host timestamps and includes dropped
presents.

Windows kept displaying images at close to 240 Hz. Just two output
intervals differed from one refresh by over 1 ms. Yet the song position
on those images sometimes advanced unevenly. An estimated **73 of 19,189**
output steps differed from elapsed display time by over 2 ms. Of the
39 unusually large advances, 31 spanned a slow swap. This is consistent
with visible stutter even when the average frame rate stays high.
The largest measured change in song time relative to the host clock
was 0.008 ms in an eight-second section across the 15 traced runs.

### Does the capture cause the stalls?

The [three extra controls](2026-12-31-opengl-swap-raw.csv) ran without
PresentMon. The first two had 11 and 28 swaps over 2 ms. During the
measured sections the game was in the foreground at every half-second
focus check. The third ran without any client or focus polling. It
had **14 swaps over 2 ms, seven over 3 ms**. These runs give direct
game timings only.

In the five traced controls, 33 of 48 intervals between successive slow
swaps were between 1.0 and 1.1 seconds. In the control without polling,
9 of 12 were in that range. We measured spacing using the host time
of each draw's song sample, within each section separately. This band
was chosen after inspecting the traces. The pattern persists without
the recorder and is irregular. The data cannot identify a specific
timer, driver task or scheduling cause.

## Policy comparison

Each row sums the two eight-second sections of one run, except for
draws/s, which are shown separately. **Swap**, **Wait** and **Gap**
count durations over 2 ms inside the swap, waiting for a GPU slot
and between successive song samples respectively. The last three
columns count estimated motion errors over the stated thresholds.
See the [section data](2026-12-31-opengl-swap.csv) for percentiles,
output counts and sample age.

| Policy | Effects draws/s | Static draws/s | Swap | Wait | Gap | >1 ms | >2 ms | >3 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Control A | 1169 | 1214 | 0 | 0 | 12 | 118 | 2 | 0 |
| Control B | 1197 | 1263 | 16 | 0 | 31 | 141 | 19 | 5 |
| Control C | 1149 | 1232 | 14 | 0 | 40 | 150 | 14 | 4 |
| Control D | 1202 | 1278 | 12 | 0 | 27 | 91 | 19 | 7 |
| Control E | 1188 | 1087 | 14 | 0 | 38 | 99 | 19 | 7 |
| Three A | 1197 | 1270 | 11 | 0 | 33 | 73 | 15 | 4 |
| Three B | 1045 | 1059 | 14 | 1 | 84 | 230 | 9 | 1 |
| Three C | 1212 | 1262 | 13 | 0 | 17 | 139 | 18 | 7 |
| One | 1211 | 1195 | 0 | 11 | 33 | 145 | 18 | 3 |
| One, early | 921 | 933 | 0 | 15 | 65 | 254 | 6 | 2 |
| Early | 1145 | 1272 | 12 | 0 | 73 | 173 | 11 | 2 |
| Flush | 1013 | 1234 | 14 | 0 | 70 | 157 | 18 | 7 |
| Postflush | 991 | 1124 | 17 | 2 | 81 | 292 | 31 | 4 |
| After | 1035 | 1179 | 7 | 8 | 85 | 263 | 14 | 4 |
| Finish | 635 | 870 | 12 | 1 | 1013 | 518 | 123 | 20 |

The first three-slot run looked promising at the 1 ms threshold.
We repeated it in the order Three B, Control D, Control E, Three C.
The improvement did not repeat. Over all runs, three slots had 42 of
11,510 steps over 2 ms (0.36%) versus 73 of 19,189 (0.38%) for two.
The median draw rate with effects was 1,197 versus 1,188. The difference
is small beside the variation between runs. Each other alternative had
only one run, so use those rows to screen candidates.

The [Windows scheduling follow-up](2026-12-31-opengl-schedule.md)
found context switches during the slow swaps. GPU draw timers for the
same frames were much shorter. Compare a second machine before
generalizing.

## What ran

This [follow-up to the dense gameplay tests](2026-12-31-dense-gameplay.md)
used one Windows release executable, built from `ebfd8b5792` with the
[diagnostic patch](../../scripts/opengl-swap-experiment.patch).
The executable reads `DEADSYNC_GL_TEST` at initialization. The patch
keeps the normal path available as `control`. For all policies the
swap timer starts immediately before the call and ends on return.
All runs used `Vsync=0` and `MaxFps=0`. OpenGL resolved the Mailbox
request to Immediate. Windows reported composed copies with GPU
GDI. This was a 1600 × 900 client on a 240 Hz display, Windows 11,
GTX 1650 SUPER, NVIDIA 610.88 and a Xeon E5-2696 v4.

The two sections cover song seconds [2, 10) with 60 fps video and
48 moving quads, then [14, 22) with the same note pattern over a still
background. The order was fixed. Each section gives about 1,920 outputs.
A motion error measures the absolute difference between the song
advance and the interval between consecutive displayed images. These
are [event order estimates](2026-12-30-backend-sync.md#image-identification).
The game timers and Windows event gaps can be read independently of that
estimate. No capture reported an audio underrun, clock fallback or
sanity failure. None of these tests measure light from the panel or
audio at the speakers.

- `control` uses two upload slots with a fence before swap. `one` and
  `three` change the slot count. `early` prepares the slot before
  gameplay samples the song clock. `one,early` combines these changes.
- `flush` and `postflush` issue `glFlush` immediately before or after
  swapping. `after` moves the fence to after the swap.
- `finish` adds a post-swap `glFinish` to the current renderer. This
  isolates one difference from 0.6.1641. The older build also had
  other rendering differences.

## Reproduction

Run in PowerShell from the repository root with the
[dense benchmark prerequisites](2026-12-31-dense-gameplay.md#reproduction).
Use a separate worktree for the test patch. Keep matching assets beside the
executable. The release build here used cached dependencies and disabled
link-time optimization.

```powershell
$base = Join-Path $PWD "target/audio-present/builds"
$src = Join-Path $base "gl-test-src"
$out = Join-Path $base "gl-test-target"
$patch = Join-Path $PWD "scripts/opengl-swap-experiment.patch"
git worktree add --detach $src ebfd8b5792
git -C $src apply --unidiff-zero $patch
$env:CARGO_PROFILE_RELEASE_LTO = "off"
cargo build --manifest-path "$src/Cargo.toml" --locked --offline --release --target-dir $out --bin deadsync
$exe = Join-Path $out "release/deadsync.exe"
$bench = "scripts/benchmark_opengl_swap.py"
python $bench ref-a --exe $exe --policy control --frames 41300
python $bench three-a --exe $exe --policy three --frames 41300
python $bench bare-a --exe $exe --policy control --game-only --frames 40000
python $bench ref-a three-a --output "$base/compare.csv"
python $bench bare-a --game-only --output "$base/bare.csv"
python -m unittest discover -s scripts -p 'test_benchmark*.py'
```

Choose fresh case names for captures, keep the client unobscured and
adjust the draw count to cover song second 22. With no `--exe` the
[reporter](../../scripts/benchmark_opengl_swap.py) reads existing
captures from `target/audio-present`. The two CSVs record the binary
and chart hashes, section boundaries and draw counts. A missing output
estimate stays blank.
