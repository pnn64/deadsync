# Native math and software rendering

The workspace now uses the dependency-free `deadlib-math` crate for rendering, presentation, themes, notefield and song-Lua transforms. Matrices retain their column-major upload layout. The math preserves the order of the floating-point operations used by the renderer and keeps song-Lua camera conjugation in f64 until the result is stored.

Software sprite setup selects FMA once per run and projects four corners together. Axis-aligned cameras skip the perspective divide when the world coordinates are finite. The software rasterizer also computes coverage and texture coordinates for four pixels at a time on FMA-capable x86 processors. Texture sampling and blending still consume those pixels in painter order. Song-Lua reuses the inverse of its screen projections while the logical viewport dimensions match.

## Gameplay frame times

The comparison used the original glam implementation at `897d9a6ea3` and the native-math change on that revision. Both executables used Rust 1.100.0 on Windows x86-64, static CRT and the workspace `local` profile, which uses release optimization and ThinLTO. The host had an Intel Xeon E5-2696 v4 and an NVIDIA GeForce GTX 1650 SUPER. Both processes used the same eight logical CPUs and above-normal priority. Other builds ran on the host during part of the series.

The `--perf-case` harness launched Quartz Hard with the `cel` noteskin, autoplay, an 854×480 window, VSync off, a 120 FPS cap and WASAPI shared audio. The software renderer used one render thread. A second software case kept 320 textured foreground sprites visible throughout capture. Each case warmed up for 96 frames and measured 360 frames in each of six runs. Run order was baseline, candidate, candidate, baseline, baseline, candidate.

| Workload | Metric | Baseline | Native math | Reduction |
| --- | --- | ---: | ---: | ---: |
| Quartz, software | Mean frame interval | 40.41 ms | 30.61 ms | 24.3% |
| Quartz with 320 foreground sprites, software | Mean frame interval | 42.70 ms | 31.81 ms | 25.5% |
| Quartz with 320 foreground sprites, software | Backend preparation p50 | 26 µs | 13 µs | 50.0% |
| Quartz, Vulkan through wgpu | Mean frame interval | 8.33 ms | 8.33 ms | Within variation |
| Quartz, Vulkan through wgpu | Mean draw time | 0.684 ms | 0.685 ms | Within variation |

Each entry is the median of three per-run values. Mean software frame intervals ranged from 40.15 to 41.58 ms on the baseline and 30.08 to 30.66 ms with native math. The foreground-sprite case ranged from 40.58 to 42.94 ms on the baseline and 31.49 to 33.07 ms with native math. Software frame tails hit the harness's histogram ceiling, so these rows use its uncapped means. Vulkan frame intervals stayed near the configured 120 FPS cap.

The local measurement bundle is under `target/deadlib-math-ab`. It includes the case manifests, binaries, a runner and the 18 JSON captures. The simfile SHA-256 is `6dbd217cc7547d475f86617841f2c58c08161d1201dbab5b212f8f3c236442c8`. The music SHA-256 is `ce431d3c03edbc81e029a23e547e387950f97e36d91cb06baa0e9165a790adad`.

Run `powershell -NoProfile -File target/deadlib-math-ab/measure_frames.ps1 -AllowBackground` to repeat the series with the retained inputs and executables.

## Correctness

The glam comparison matched 100,000 finite cases bit for bit across matrix multiplication, inversion, point projection and f64 camera conjugation. Software checks covered 100,000 sprite inputs, including signed zeros, overflow and zero-W rejection. The 480 frame and stripe comparisons matched 127,080 attachment pixels, and packed rasterization matched the scalar pixel callback order and color bits.

The song-Lua playback suite passed 271 tests, including the native manual-player geometry and capture-buffer checks. The native crate also compiles for AArch64 macOS, i686 Windows and i586 Linux.
