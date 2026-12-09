# DirectX (Preview): Deadsync integration

2026-12-09. The third pass integrates the previously measured independent
Direct3D 11 scene into the actual game facade. The renderer setting and
graphics menu expose **DirectX (Preview)** on modern Windows, including
x86. Native OpenGL, Vulkan, Metal and the existing previews are unchanged.
The retired DirectX/DX12/wgpu names still resolve to native OpenGL.
An explicit preview configuration also falls back to OpenGL on other
platforms and the special Windows 7 target; it does not add D3D imports
to that compatibility build. The preview crate still has no Cargo
dependencies; only the Windows section of the render facade references it.

## Integration and pacing contract

- Win32 HWND is borrowed from a retained window, with device and swap
  chain dropped before the window. No extra context, window, thread or
  resource queue.
- Borrow verified layouts of the actual producer's sprite, mesh, model
  instance and camera slices. Retain core-resolved textured mesh
  identities, and reuse scratch for ordered attachment graphs.
- Grow texture generations, target and camera capacity, and each GPU
  stream budget geometrically at exceptional high-water marks. A new
  D3D stream allocation does not discard its slot retirement query;
  outstanding immediate-context commands retain their old resources.
  No global idle on stream growth. Bounded retained geometry can
  fall back to transient data.
- Texture creation and RGBA/YUV updates consume borrowed data immediately
  on the owning context. No extra CPU staging copy or per-frame image
  allocation. Retirement invalidates logical IDs; already-submitted
  work retains its resources.
- Keep the two-slot/latency-one event-query path measured in the
  first two passes. A 2 ms bounded admission attempt after scene
  preparation may defer a busy frame rather than enqueue another
  stale scene. Game and audio time remain unchanged. Driver calls
  themselves are not hard-real-time.
- VSync uses DXGI interval one. With VSync off, Immediate requests
  tearing if supported; Mailbox uses interval zero without the tearing
  request. This is not an explicit mailbox swap-chain API; timing
  traces do not assert a Vulkan mailbox or physical scanout clock.
  Runtime changes do not recreate the device or swap chain.
- A pending screenshot survives suspension or a deferred presentation.
  Capture is requested on the next accepted real frame; the dimensions
  belong to that capture. Nonzero resize drains the old swap chain
  before resource recreation. Resize/restore, projection update,
  texture replacement, VSync and disposal flow through the standard
  backend API. No changes to other backends or frame limiter.

## Facade correctness

Release fat-LTO external A/B host
`target/directx-facade-ab/directx-facade-ab.exe`, SHA-256
`d5de4373fea21c83ea3b9fa6fd08dbb4b841a376cb3e0f7b9a259015776ff44c`.
Both backends now use the actual public `deadlib-render` facade with
a visible window, including the image creation/update calls, core
geometry resolution, stream conversion and screenshot path.

| Case | Captures | Exact | Delta 1 channels | Delta 2 channels | Larger |
|---|---:|---:|---:|---:|---:|
| Sprite/mesh/video | 168 | 76 | 23,124 | 6 | 0 |
| Full material/depth/geometry | 168 | 88 | 6,468 | 92 | 0 |
| Lua attachment graphs | 540 | 540 | 0 | 0 | 0 |

All 876 images reproduce precisely the previous standalone parity
numbers. All alpha values and 99.908% of all RGBA channels are exact;
the bounded main RGB rounding differences are at most two 8-bit
levels. All AFT images are byte-identical. The lifecycle case forces
growth beyond 1,024 live image IDs and all four initial stream budgets,
replaces and retires a texture, captures exactly after growth and
suspension, preserves the pending screenshot, presents with VSync
and both non-VSync policies, changes the actual surface dimensions
and restores the original output.

Run `tools/compare_native.py facade` from the crate, then select
`facade-native` or `facade-preview` in the same comparison host.
The README lists the complete commands. Developer-only benchmark
dependencies remain outside the standalone crate.

## Actual facade timing

Same x64 Windows 11 / GTX 1650 SUPER / 610.88 / E5-2696 v4 machine as the
standalone experiment. Same 960x540 visible window, immediate policy,
disabled VSync, 240 warmups, 75% RGBA and 640x360 YUV420 updates.
The mixed scene has 1,025 sprites and 73 ops; the full scene has 1,026
sprites, 82 main ops, four model instances and three Lua targets
(98 additional ops). Both builds use the real facade and asset APIs.
A bounded submission is counted only if accepted. All attempts in
the following runs were accepted and both backends had zero warm
Rust allocations/reallocations.

| Scene | Rate | Backend | Attempts | Draw p50 ms | p99 ms | p99.9 ms | Accepted interval p99 ms | Missed cadence ticks |
|---|---:|---|---:|---:|---:|---:|---:|---:|
| Mixed | 240 | GL | 2400 | 0.138 | 1.314 | 5.601 | 5.286 | 13 |
| Mixed | 240 | DX | 2400 | 0.164 | 0.754 | 0.997 | 4.795 | 0 |
| Full | 240 | GL | 4800 | 0.146 | 0.414 | 1.377 | 4.724 | 0 |
| Full | 240 | DX | 4800 | 0.197 | 0.301 | 0.419 | 4.362 | 0 |
| Full | 480 | GL | 4800 | 0.143 | 0.410 | 1.325 | 2.519 | 3 |
| Full | 480 | DX | 4800 | 0.187 | 0.288 | 0.676 | 2.426 | 4 |

An additional native GL run with its normal explicit pressure-finish
policy at 240 Hz took 1.797 ms median, 2.536 ms p99, 2.923 ms p99.9
and missed three cadence ticks. DX does not require this context-wide
pressure synchronization.

| Uncapped, 6,000 accepted | GL submissions/s | DX submissions/s | GL draw p99 ms | DX draw p99 ms |
|---|---:|---:|---:|---:|
| Mixed | 1268.30 | 2331.26 | 1.249 | 0.847 |
| Full | 787.70 | 1586.03 | 1.746 | 0.809 |

The full scene achieved 2.01x throughput and 54% lower uncapped p99.
At 240 Hz full scene, p99 improved 27% and p99.9 improved 70%.
Capped median work is about 26-51 us higher, so this is not an
across-every-metric latency win. Some host cadence outliers still
exist, and the game clock is independent of acceptance. In particular
the 480 Hz maximum draw in this run was 3.814 ms for DX and 3.415 ms
for GL even though DX p99/p99.9 were markedly lower. This is a preview
rather than a guarantee of no stutters.

## Actual Lua gameplay and tune

The built debug application (not shipping whole-program release LTO)
ran the existing strict `--perf-case` harness on the installed
Dyscontrolled Galaxy Challenge dance-single chart
`0c89daaf7e2be484`, baked Lua with 30,497 eases and 89 overlays,
autoplay, P1, 1x music rate, 854x480 window and 240 FPS cap,
VSync off/Immediate, actual 240 Hz monitor and shared WASAPI at 48 kHz
without fallback. Isolated identical settings differed only by renderer.
Each case had 240 warmup and 4,800 measured frames. All four cases
produced validated artifact JSON and raw frame CSV, all frames accepted,
no audio underruns.

The original integration did not meet the game-path tail gate:
GPU stream upload p99 was 790 us even on small gameplay frames,
whereas native GL was 19 us. Trace row 3256 also recorded a 5.504 ms
backend prepare as newly visible model geometry increased the draw
count sharply. Rather than accepting the synthetic benchmark alone,
two changes removed the measured sources of spikes:

1. Use WRITE_NO_OVERWRITE for the facade's retired per-slot vertex
   and instance streams, rather than renaming the entire dynamic
   buffer on each small frame. For constant-buffer ranges, use the same
   strategy only when D3D11_OPTIONS advertises
   MapNoOverwriteOnDynamicConstantBuffer; otherwise keep the discard or
   small-buffer fallback. Complete slot retirement precedes every write.
2. Replace individual retained-mesh driver allocations during drawing
   with a pre-warmed, bounded append-only geometry arena (16 MiB cap
   by default). New geometry is staged in reusable CPU storage, written
   into disjoint never-reused ranges in one map/unmap per accepted
   frame. All existing retained references stay valid even when a new
   region is appended while older reads are in flight. No frame is
   forced to idle for this operation.

The standalone compact benchmark retains its existing default;
the facade selects retired-slot uploads. The new default is selected
on actual measured gameplay, not by assuming one D3D map flag is
always faster on every machine.

| Actual application (ms) | GL initial | DX initial | GL repeat | DX tuned |
|---|---:|---:|---:|---:|
| Draw median | 0.103 | 0.146 | 0.103 | 0.144 |
| Draw p99 | 0.308 | 0.940 | 0.381 | **0.248** |
| Worst draw | 1.234 | 5.946 | 1.599 | **0.588** |
| Backend upload p99 | 0.019 | 0.790 | 0.016 | 0.027 |
| Worst backend prepare | 1.073 | 5.504 | 1.145 | **0.255** |
| Frame interval mean | 4.1664 | 4.1663 | 4.1664 | 4.1707 |
| Frame interval p99 | 4.687 | 4.975 | 4.831 | 4.895 |
| Worst frame interval | 7.098 | 10.500 | 6.419 | 10.621 |
| Deferred / measured | 0/4800 | 0/4800 | 0/4800 | 0/4800 |

The tuning cut the preview's gameplay draw p99 by 74%, worst draw
by 90%, and upload p99 by 97%. Compared with the same-executable
native repeat, the tuned backend's draw p99 is 35% lower and maximum
63% lower, even though the median is still 41 us higher.
Actual frame interval p99 is near parity (1.3% worse). The largest
remaining interval at row 2651 is mostly a 9.128 ms redraw gap
(including 3.832 ms redraw delivery delay); draw itself is 0.179 ms
and the previous frame's draw 0.135 ms. It is important not to claim
that lower backend cost eliminates OS/scheduler or game-loop jitter.

Initial application SHA-256
`feefdca03eafca151c99220e19d82cacf2c340e4496d72423a16f95e283ead13`.
Tuned same-executable pair SHA-256
`bdaf49ea51936e6d42280b891e84cddb2bf37cf48d923136fc4fdee9a762dc35`.
All source-independent manifests, canonical isolated INIs, validated
JSON, CSV and logs are under
`target/directx-facade-ab/live-{native,preview}{,-tuned}/`.
The user's regular configuration was unchanged.

## Final tuned facade recheck

New release facade host SHA-256
`1d7c89e3a29b2552d891ce15662a05e3f94602a37d33dd80eef5a0df1bd4338e`.
The lifecycle test and all 876 reference images again passed exactly
the same gates, including all 540 byte-identical AFT images. This is
the actual final NoOverwrite/append-arena application path.

| Full scene, capped | GL p50 / p99 / p99.9 ms | Tuned DX p50 / p99 / p99.9 ms | GL / DX interval p99 ms |
|---|---:|---:|---:|
| 240 FPS, 4800 attempts | 0.151 / 1.066 / 3.041 | 0.199 / 0.303 / 0.476 | 5.160 / 4.363 |
| 480 FPS, 4800 attempts | 0.147 / 2.688 / 13.306 | 0.188 / 0.309 / 0.676 | 3.951 / 2.394 |

Native GL had more driver-present outliers during this repeat than the
initial run (158 missed cadence ticks at 480 Hz). The tuned DX remained
in the same narrow p99 range as its initial measurements and missed
no absolute cadence ticks in the final capped runs. Both accepted
all capped attempts. Do not attribute the entire run-to-run native
variation to the change in DX upload method.

| Uncapped, 6000 attempts | GL accepted/s | Tuned DX accepted/s | GL p99 work ms | Tuned DX p99 work ms |
|---|---:|---:|---:|---:|
| Mixed | 1126.19 | 2442.00 | 1.365 | 0.552 |
| Full | 772.78 | 1573.49 | 1.813 | 1.179 |

The full scene still submits about twice as many frames per second.
One uncapped full-scene attempt deferred; 5,999/6,000 were accepted,
and uncapped p99.9 work in this run was worse (3.566 vs 2.634 ms).
The capped rhythm workload and actual gameplay draw-tail improvement
justify retaining the tuned path as a preview, not replacing the
established backends. All facade timings had zero warm Rust allocations
and reallocations. The trace does not measure physical scanout.

## Validation and scope

Passed the complete x64 Windows application build and the real-game
cases, 7 standalone release unit tests, 5 explicit real-device tests
(including FL10.0, camera fallback/ranges, append-only arena ranges
across in-flight work, texture generations and resource growth),
27 render-core tests, renderer config round-trip and theme choice
tests, architecture isolation/bridge guard, and strict Clippy on
all DirectX preview targets and the render facade library.
The broader facade test-target Clippy run reports pre-existing
clone-on-Copy and manual-is-multiple-of warnings in unrelated test
fixtures; no unrelated test code was changed. Windows x86 facade,
Windows ARM64 standalone, and Linux x64 portable core/preview
compile checks passed. Dependency tree lists only the preview crate.
The Windows 7 target intentionally does not link this preview.
Actual Windows x86/ARM64, other GPUs/drivers, fullscreen and longer
sessions remain follow-up hardware validation. The opt-in backend
is ready for local gameplay testing; the default renderer is unchanged.
