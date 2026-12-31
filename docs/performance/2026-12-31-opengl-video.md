# OpenGL video uploads under CPU pressure

**One shared pixel unpack buffer reduced estimated motion errors over
2 ms by 73% during video and effects.** Draw throughput fell by 2.4%.
This comparison used a game restricted to two physical cores on one
Windows NVIDIA machine. It supports changing how the renderer sends
video to the GPU. We found no reason to adjust the song clock.

## Matched runs

We compared direct uploads (`glvideo-control-a/b`) with staged uploads
(`glvideo-pbo-a/b`) in the same executable with default driver settings.
A separate driver thread handled presentation in every run. Each column
covers two eight-second effects sections. See the [per-section results](2026-12-31-opengl-video.csv).

| During video and effects | Direct | Staged |
| --- | ---: | ---: |
| Draws per second | 1,055 | 1,030 |
| Displayed transitions | 3,838 | 3,837 |
| Estimated motion errors over 1 ms | 1,298 | 812 |
| Over 2 ms | 345 (8.99%) | 94 (2.45%) |
| Over 3 ms | 30 | 22 |
| Upload phases over 1 ms | 444 | 0 |
| Song sample gaps over 2 ms | 239 | 137 |
| Swaps over 2 ms | 25 | 58 |
| Mean of the two median image ages | 10.02 ms | 10.18 ms |

The 2 ms counts fell from 167 to 67 in pair A and 178 to 27 in pair B.
The largest errors improved less consistently. Pair A had 16 above
3 ms with staging and 12 without. Slow swaps increased even as slow
uploads disappeared. A single stall can disturb multiple displayed
transitions, so these counts do not measure distinct freezes.

With a still background, errors over 2 ms totaled 14 direct and 8 staged.
In one unrestricted comparison with effects, the counts were 17 and
10, with one display interval over 6.25 ms in the staged run. More
machines and repeats are needed to judge that smaller difference.

Alternating between two texture images gave 55 and 170 errors over 2 ms
with effects. Combining that approach with staging gave 188 in one run.
We kept a single texture image and a single staging buffer.

## Clock stability and final renderer check

The longer captures cover 60 seconds each, including the still section.
All used the same CPU restriction. Negative display change means the
estimated displayed song position moved slightly closer to real time.

| Run | Song minus host change | Display minus song change | Display minus song range |
| --- | ---: | ---: | ---: |
| Original, default driver | −0.068 ms | −0.223 ms | 0.617 ms |
| Original, threading off | −0.070 ms | +0.016 ms | 0.232 ms |
| Staging experiment B, default driver | −0.067 ms | −0.163 ms | 0.363 ms |
| Final renderer with counters, default driver | −0.068 ms | −0.179 ms | 0.260 ms |

The temporary per-executable driver setting reduced the original
renderer’s errors over 2 ms from 47 to 1 in the effects section of
the long runs, but the still section had six long display intervals
with threading off. The test profile was removed. The renderer leaves
driver settings alone.

The separate `glvideo-pbo-verify` build staged all 719 video updates.
Its slowest effects upload was 0.577 ms. There were 36 estimated errors
over 2 ms during effects and 8 in the still section. No run reported an
audio underrun, clock fallback or audio sanity failure. The timing data
shows short disturbances, with little sustained movement over one
minute. It cannot establish zero drift over longer songs or on older PCs.

## Compatibility

The [renderer](../../crates/deadlib-render-backend-gl/src/scene.rs)
enables staging for dynamic YUV420 video on native Windows NVIDIA
OpenGL with VSync off and persistent uploads available. It uses
[coherent buffer storage](https://registry.khronos.org/OpenGL/extensions/ARB/ARB_buffer_storage.txt)
and [byte offsets for the three planes](https://registry.khronos.org/OpenGL-Refpages/gl4/html/glTexSubImage2D.xhtml).
The [buffer](../../crates/deadlib-render-backend-gl/src/scene/video.rs)
holds one frame, about 1.32 MiB for 720p. The game reuses it only
after the next draw’s fence has retired. If it is busy, too small,
unsupported or unavailable, the game takes the original direct path
without waiting for staging space. Other platforms and still-image
uploads keep the original path. All 168 images in a separate renderer
comparison matched the reference byte for byte.

## Measurements and limitations

All runs used **VSync off, no FPS cap**, 1× playback with shared WASAPI,
and the [dense gameplay chart](2026-12-31-dense-gameplay.md#what-ran).
The WGL interval was zero. Mailbox resolved to Immediate. The 1600 × 900
window ran on the 240 Hz display of a Windows 11 PC with a Xeon E5-2696 v4
and a GTX 1650 SUPER running NVIDIA 610.88. We used the
[thread and presentation checks](2026-12-31-opengl-threading.md#method-and-limits)
and no kernel stack capture. We count each step between consecutive
shown images once. Motion error is the absolute difference between the
song advance on those images and the time between display events.
Image identity on OpenGL is an estimate based on checked event order.

The restricted game inherited Windows affinity mask `0x500`, logical
processors 8 and 10 on separate physical cores. The recorders and the
rest of Windows kept their usual processor access. This increases CPU
contention in the game and its driver threads. It cannot reproduce a
slower GPU, an older driver, less memory, or the clock speed of another CPU.

The two sections cover song seconds [2, 10) and [14, 22). A sample gap
spans consecutive game reads of the song clock. A slow upload is over
1 ms in the game's asset upload phase. The probe counts YUV and RGBA
updates over the whole run. The video contributes three YUV planes.
For staged transfers on this driver, the graphics trace contains an
additional group of three signals between a present and a semaphore
stop. The reporter requires one group per staged update, checks the
thread and timestamps and keeps all original presentation signals.

For the longer timing check, we compute one median per song second.
`audio_trend_ms` tracks song time minus the host timestamp of the sample.
`age_trend_ms` tracks display time minus sample time. `phase_trend_ms`
tracks display time minus song time. Each change compares the last three
one-second medians with the first three. `phase_range_ms` is the maximum
minus minimum one-second median. The CSV repeats these whole-run metrics
on both section rows. The window is [2, 22) or [2, 62) when covered.
Short jumps can occur even if the longer trend stays close to zero.
No optical sensor or external audio loopback was used.

## Reproduction

Follow the [schedule build instructions](2026-12-31-opengl-schedule.md#reproduction)
at `ebfd8b5792`. Apply the [upload experiment](../../scripts/opengl-video-experiment.patch)
on top of the schedule probe before building. Compile the
[graphics recorder](2026-12-31-opengl-worker.md#reproduction) as well.
Use a fresh name per capture and keep the game unobscured. In PowerShell,
`$src` is the isolated source tree and `$exe` is its instrumented binary.

```powershell
# Apply before the release build
git -C $src apply --unidiff-zero (Resolve-Path scripts/opengl-video-experiment.patch).Path
# After building, choose an allowed CPU mask for the test machine
$bench = "scripts/benchmark_opengl_threading.py"
python $bench ref --exe $exe --threading auto --video-upload control --cpu-mask 0x500 --frames 37400
python $bench staged --exe $exe --threading auto --video-upload pbo --cpu-mask 0x500 --frames 37400
python $bench ref staged --output target/audio-present/upload.csv
```

Omit `--cpu-mask` for unrestricted runs. The other test policies are
`ring` and `pbo-ring`. Driver settings remain external to the script.
A longer run needs enough frames to cover song second 62 and must finish
before the song and capture timeouts. The graphics trace checks are
specific to the event sequence observed on this system.

To check the final renderer, use a separate source tree containing the
renderer changes described above. Apply only the two probes below before
building. Omit the upload experiment patch. Here `--video-upload pbo`
tells the reporter to check that staging occurred. The renderer itself
selects the path. The verification run used 85,000 frames.

```powershell
$scene = "crates/deadlib-render-backend-gl/src/scene.rs"
git -C $src apply --unidiff-zero --exclude=$scene (Resolve-Path scripts/opengl-schedule-experiment.patch).Path
git -C $src apply --unidiff-zero (Resolve-Path scripts/opengl-video-trace.patch).Path
```
