# OpenGL Mailbox pacing with VSync disabled

Keep the two-slot default while investigating player sync. It gave the
highest throughput and shortest typical swap intervals in the mixed scene.
The old post-swap wait reduced outstanding GPU work at the cost of throughput
and more skipped ticks under a frame cap. Neither result establishes the
age of the audio sample when an image reaches the player.

## What changed since v0.6.1641

In v0.6.1641, OpenGL called `glFinish()` after the swap when the shell
requested Mailbox backpressure. The current renderer inserts its fence
**before** the swap and checks it when reusing the upload slot. With two
slots the CPU can start another frame before checking the previous frame's
fence. With one slot it checks that fence at the next draw, after the game
has already sampled its state. Waiting there can make that sample older.

This experiment uses the current `SceneRenderer` at `3a0ee34bf` for all
three policies. The finish variant keeps two slots and adds the old
post-swap call. This isolates the synchronization change from differences
in rendering code between releases.

## Uncapped results

The gap columns measure time in milliseconds between successive successful
draw returns. FPS counts accepted submissions per second.

| Scene | Policy | FPS | Gap p50 | p95 | p99 | p99.9 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Static | Two slots | 1,248 | 0.785 | 1.022 | 1.311 | 1.969 |
| Static | One slot | 1,234 | 0.792 | 1.025 | 1.318 | 1.861 |
| Static | Post-swap finish | 1,062 | 0.904 | 1.273 | 1.593 | 2.003 |
| Mixed | Two slots | 814 | 1.206 | 1.464 | 1.737 | 3.356 |
| Mixed | One slot | 662 | 1.478 | 1.798 | 1.954 | 2.443 |
| Mixed | Post-swap finish | 628 | 1.558 | 1.878 | 2.033 | 2.390 |

Two slots improved the mixed scene through p99. At p99.9 the ordering
reversed. Only one of 9,586 mixed two-slot gaps exceeded 4.167 ms, compared
with one of 7,930 with one slot and zero of 7,525 with finish. Longer
traces would help distinguish rare stalls from ordinary run variation.

In the uncapped mixed scene, switching to one slot reduced median time
inside the swap from 0.930 to 0.065 ms. The median wait to reuse the
upload slot grew from 0.153 to 1.270 ms. Timing just the swap would
give the wrong impression of how fast the whole frame was.

## Capped mixed scene

Skipped ticks are totals across three four-second runs per policy and cap.

| Policy | 240 FPS gap p99 (ms) | Skipped ticks | 480 FPS gap p99 (ms) | Skipped ticks |
| --- | ---: | ---: | ---: | ---: |
| Two slots | 4.365 | 0 | 2.389 | 6 |
| One slot | 4.560 | 2 | 2.298 | 39 |
| Post-swap finish | 5.347 | 6 | 2.564 | 92 |

The 480 FPS misses were concentrated in particular runs. All 39 misses
with one slot occurred in round two. With finish, 78 of 92 occurred in
round three. These counts describe the test scheduler on this machine.

## What remains after the swap

A separate uncapped test runs 128 bursts of 32 frames. It calls
`glFinish()` on the last frame of each burst and times that frame from
draw entry through completion. In the finish variant the usual post-swap
call doubles as the probe. The probes always land on a texture update in
the mixed scene. They never enter the FPS or gap distributions.

| Mixed scene | Draw start through completion p50 (ms) | Post-swap wait p50 (ms) |
| --- | ---: | ---: |
| Two slots | 2.720 | 1.476 |
| One slot | 2.919 | 1.409 |
| Post-swap finish | 1.576 | 0.370 |

The 1.14 ms difference between two slots and finishing every frame includes
any prior work the driver had queued. It is a useful reason to trace the
interval from sampling the audio clock to presentation in actual gameplay.
Using it as an offset correction would be premature.

## Method

The Windows release scene host ran in a visible 1600 × 900 window on a
1920 × 1080 display at nominal 240 Hz. The machine had a Xeon E5-2696 v4
and a GeForce GTX 1650 SUPER with NVIDIA 610.88. WGL used the compatibility
profile, swap interval zero, persistent uploads and single-version textures.

The static scene draws a fixed background, 1,024 note sprites and interleaved
geometry. The mixed scene adds textured meshes, three offscreen passes and
RGBA and YUV updates on three of every four frames. The host supplies these
updates directly to the renderer. It omits the game's audio, input, gameplay,
Lua execution and video decoding.

Each case warms up for 256 frames and collects four seconds of samples.
Each policy runs once in each position over three rounds. The capped tests
use absolute deadlines with an 800 µs spin margin. A missed tick means the
test scheduler had to skip a target. All tests allow 16 ms for admission.

FPS counts accepted frames per elapsed second including any post-swap wait.
The host timestamps successful draw returns immediately before any added
`glFinish()`. The gap between two returns includes the preceding frame's
post-swap wait. Neither number measures monitor scanout. Percentiles use
nearest rank within each run. The tables use the median of the three run
values. With only a few thousand frames per run, p99.9 is sensitive to
individual stalls.

All 118,631 measured throughput frames and 2,304 probe endpoints succeeded.
All nine runs produced the same reference captures for the static
(`15bfe1584d5e095b`) and mixed (`24138eeb546c50f6`) scenes before timing.
In a separate run of the scene host's `preview pixels` test, all 168 RGBA
captures matched byte for byte between one and two slots. Both passed
the lifecycle checks.

## Reproduction

Run on Windows from the repository root with Python 3.10+ and the Cargo
dependencies cached for the existing offline comparison tool.

```powershell
python crates/deadlib-render-backend-gl/tools/compare_mailbox.py
```

The tool rotates the policies, checks both reference captures and writes
timings and logs to `target/gl-preview-scene-ab/mailbox/`. Use
`--report-only` to regenerate the [per-run summary](2026-12-30-opengl-mailbox.csv).
The CSV reports per-frame work from draw entry through any post-swap wait.
The wait and swap columns measure the renderer's slot preparation and
swap calls separately. Individual percentiles can come from different frames.
