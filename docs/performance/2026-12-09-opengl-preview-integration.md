# OpenGL (Preview): DeadSync integration

## Scope

The graphics renderer choice and `VideoRenderer` setting now support
`OpenGL (Preview)` as an opt-in backend on modern Windows x64/x86. The
minimum driver contract is desktop OpenGL 3.3 with an accelerated WGL
surface. The existing `OpenGL` implementation and defaults are unchanged;
non-Windows and the Windows 7 target resolve the portable config alias to
ordinary OpenGL. The standalone preview has no Cargo dependencies; only
`deadlib-render` directly uses it, behind the Windows target gate.

The bridge uses the production asset registry and render-thread context.
RGBA/YUV uploads consume borrowed pixels directly before submission, in GL
stream order; no intermediate ownership/copy. Asset replacement retires the
logical ID and GL object. Native-layout sprite/mesh/instance/camera streams
are borrowed directly when there are no targets. For graphs, only the needed
disjoint vertex/instance ranges are copied to retained scratch arrays. Core
textured mesh resolution retains stable signatures and bounded cached GPU
geometry. The ordered target descriptor iterator borrows immutable ranges,
so no additional per-frame vector of borrowed pass objects is needed.

Initial upload stores, texture arena, target slots and host scratch have
geometric growth rather than a fixed artificial complexity limit. Exceptional
GPU buffer high-water growth waits for existing GPU reads, then recreates
mapped stores and their VAO bindings. Ordinary frames reuse those stores.
Texture arena growth preserves all live indices/generations. All texture
updates, resize, projection, VSync, screenshots, retirement and cleanup use
the same facade API as the existing renderer. Screenshot dimensions belong
to the captured image; if the surface is suspended or a GPU slot is busy,
a pending request is kept until an actual presentation succeeds.

Two slots with coherent mapping (fixed-store SubData when unavailable),
Single physical dynamic images, no per-frame context-wide pressure finish.
The explicit client fence wait has a 2 ms budget. If it expires, the draw
is deferred and game/audio time continues unchanged; the next frame samples
new state. The existing WGL swap interval controls VSync; unsynchronized
Mailbox/Immediate choices use this bounded-slot strategy, not an emulated
promise of true mailbox or display feedback. Deferred frames are counted in
`present_deferred_frames` and bit 5 of the raw frame trace `flags`.

Direct sampling of the same currently attached AFT image is still rejected
because native GL leaves that feedback undefined. Cross-target history and
preservation work. Standalone non-Windows context factories are not part of
this integration. None of the existing renderer choices is removed.

## Facade correctness

Release/full-LTO scratch host `target/gl-preview-facade-ab/facade.exe`
(SHA-256 `A88E98E348D75A74893D5B6D824627839D5376C8C49EBD9B3791E4A8DB93930F`)
selects the actual `deadlib-render` facade for both native and preview, with
the identical engine records and asset update calls. All 168 earlier
sprite/mesh/video captures, 168 material/depth/geometry captures and 540
AFT graph captures match byte-for-byte (876 complete 96x96 RGBA images).
The new lifecycle case additionally forces texture arena growth beyond 1,024
handles, all four GPU stream budgets to grow, retains the exact existing
scene output, tests texture replacement and retirement, suspended screenshot
retention/resume, and both VSync configurations.

## Release facade timing

Windows x64, GTX 1650 SUPER / NVIDIA 610.88, Rust 1.100.0. Visible 960x540
window, immediate swap on both backends. The full workload includes 1,026
sprites, 82 main ops and three target passes (98 further ops), 640x360 YUV
and 4x4 RGBA updates on 75% of frames. The simple workload is 1,025 sprites,
73 ops, no AFT. Times now include **the real facade bridge and asset update
calls** on both sides. 120 warmup frames and 4,800 measured full frames, or
2,400 simple ones. Native pressure is the existing full-context finish,
preview always bounds slots. All measured submissions were accepted in
these tests; render-call allocation/reallocation counts were zero for both.

| Full scene | 240 Hz p50 ms | p99 ms | max ms | Missed cadence ticks | Uncapped FPS | Uncapped draw p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Native pressure | 1.8508 | 3.6783 | 24.8772 | 53 | 588.65 | 2.5708 |
| Native no-pressure | 0.1628 | 1.0066 | 2.5875 | 21 | 721.57 | 1.9866 |
| Preview | 0.2107 | 0.9828 | 5.5614 | 16 | 758.83 | 2.0204 |

Capped accepted-interval p99: 4.9842 ms vs native no-pressure 5.3567 ms.
Uncapped throughput +5.2% vs no-pressure and +28.9% vs pressure; p99.9 draw
2.7630 ms vs 3.0987 ms and 4.8008 ms respectively. This run did not establish
a universal capped latency win: median and maximum draw time vs native
no-pressure were worse, and scheduling still missed cadence ticks.

| Simple scene | 240 Hz p50 ms | p99 ms | max ms | Missed ticks | Uncapped FPS | Uncapped p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Native no-pressure | 0.1417 | 0.4662 | 1.5303 | 1 | 991.79 | 1.8945 |
| Preview | 0.1744 | 0.4346 | 1.5764 | 3 | 1115.93 | 1.3869 |

Simple accepted-interval p99 was 4.6512 vs 5.5866 ms. Uncapped throughput
+12.5%, and uncapped p99 -26.8%. Actual screen scanout is not measured by
this host. Keep native GL as the fallback and do not claim stutter-free
behavior on all machines or workloads.

Reproduce using `python crates/deadlib-render-backend-gl-preview/tools/compare_native.py facade`;
select `facade-native` / `facade-preview` with the existing `pixels`,
`full-pixels`, `aft-pixels`, `bench` and `full-bench` commands. Logs and
reference images are under `target/gl-preview-facade-ab/`.

## Actual application smoke and gameplay timing

The rebuilt `target/debug/deadsync.exe` was exercised through the existing
`--perf-case` shipping-path harness on the installed **Dyscontrolled Galaxy**
Challenge chart (`0c89daaf7e2be484`), baked Lua, autoplay, one player, shared
WASAPI output, 854x480 window, 240 Hz monitor, immediate/VSync off, 240 FPS
cap. Two isolated data directories preserve the user's normal configuration.
The first preview launch played through all 4,800 requested measured frames,
but the harness rejected its artifact because an old test INI gained two new
canonical settings. Repeating with the canonical INI and updated hash
produced complete validated reports for both backends. Lua compilation
reported 30,497 eases and 89 overlays in both cases. 240 warmup and 4,800
measured frames each. No renderer or playback initialization error.

| Debug application on actual Lua chart | Native GL | OpenGL Preview |
| --- | ---: | ---: |
| Measured frames | 4,800 | 4,800 |
| Deferred frames (JSON and CSV flag) | 0 | 0 |
| Mean frame interval (ms) | 4.1666 | 4.1690 |
| Frame interval p99 (ms) | 5.149 | 5.502 |
| Frame interval max (ms) | 8.939 | 10.182 |
| Draw p50 (ms) | 0.106 | 0.118 |
| Draw p99 (ms) | 0.413 | 0.936 |
| Explicit wait p99 (ms) | 0 | 0.005 |

Native was smoother in this particular capped debug run. The preview's
higher release-facade throughput does not establish that it is faster in
all actual charts, and the game trace is not a measured scanout trace.
This is why the preview is opt-in, not a replacement or default. Both
reports and their raw frame CSVs are preserved under
`target/gl-preview-facade-ab/live-{native,preview}/capture/`.

Validation: complete Windows x64 application check/build; 20 release preview
unit tests; canonical renderer config and theme choice tests; OpenGL and
Vulkan isolation/bridge architecture tests; Clippy for the preview/facade
with `--no-deps -D warnings` (pre-existing unrelated dependency warnings
prevent the full dependency lint run); Windows x86 facade compile check;
Linux x64 core and standalone preview compile checks. A full Linux facade
cross-check on this Windows host was blocked by the existing libdbus-sys
pkg-config/sysroot requirement, not a preview dependency. The crate's
`cargo tree -e all` lists only itself.
