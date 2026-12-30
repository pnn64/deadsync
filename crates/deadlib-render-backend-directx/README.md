# Native DirectX renderer (Direct3D 11)

On modern Windows, select **DirectX** in Graphics options or set
`VideoRenderer=DirectX`. DeadSync uses the ordered scene path. The
compact sprite path is available for standalone tests. Older settings
such as `DirectX (Preview)` and `directx-preview` still select DirectX.
The retired `dx12` and `DirectX (wgpu)` aliases still resolve to
native OpenGL; DirectX falls back to OpenGL on non-Windows and on
the Windows 7 target.

The implementation uses only Rust std, the Windows D3D11 runtime,
DXGI interfaces obtained through the device, and ordinary Win32
window/timer services. There are zero Cargo dependencies, no build
script, no COM wrapper dependency, no runtime shader compiler, and
no dependency on the game's window or scene crates. The original compact
48-byte RGBA atlas sprite path is retained. The independent ordered-scene
API now accepts the full sprite, colored and textured mesh, RGBA/YUV420,
retained geometry, camera, blend/depth and Lua attachment contracts.

## Why D3D11 rather than D3D12?

| Design | Purpose |
| --- | --- |
| D3D11 feature level 10.0 minimum, Shader Model 4 bytecode | Support a useful older-hardware path and avoid a D3D12-only requirement. No silent software rasterizer fallback; WARP is a diagnostic option. |
| One immediate context, single owning thread | No context locks, deferred-context merge, scene queue or cross-thread resource handoffs. COM objects are released deterministically. |
| Flip discard preferred, sequential then legacy discard fallback | Minimize compositor copies on newer Windows while retaining the original DXGI window path on older runtimes. |
| Capability-checked tearing, frame-latency waitable object, bounded nonblocking present | Limit outstanding presentation work, reduce backlog and avoid blindly blocking on a full queue. A waitable object is a queue admission signal, not GPU completion or scanout. |
| Two persistent CPU upload slots and one immutable atlas/index buffer | One instanced draw in painter order with no per-object bindings, heap allocations or shader compilation on warm draws. |
| D3D11 event queries, no-flush completion checks | Reuse only a retired GPU slot. The modern timeline fence was tested but rejected as the default on this driver because Signal was more expensive than event-query retirement. |
| Slot-retirement and queue-admission deadline | Skip busy attempts instead of overwriting in-flight resources or buffering obsolete scenes. No forced global wait in the ordinary path. |
| Exact rational host cadence, reusable high-resolution Win32 timer | Keep the schedule independent of successful submissions and audio/song time. Fall back to the ordinary clock wait if high-resolution timers are unavailable. |
| Late preflight API | A caller can wait for admission before sampling the latest song/scene state rather than waiting while holding stale input. |
| Cold explicit capture, resize and wait-idle | Readback, resource creation and swap-chain destruction are not normal frame work. |

This follows Microsoft's [DXGI flip-model guidance](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/for-best-performance--use-dxgi-flip-model).
The legacy swap path and shader model are separate choices from the
runtime's newer optional capabilities. The measured default is
'EventQuery', indexed geometry, WRITE_DISCARD upload, two slots, two
swap-chain buffers and maximum frame latency one. Optional variants are
retained for reproducible experiments. None of these choices guarantees
hard real-time behavior: a driver/API call, OS scheduler or compositor
can still stall. DXGI-reported refresh statistics, if available, are
reported separately from GPU retirement and accepted present requests.

## Run it

From the repository root in PowerShell:

```powershell
cargo run --release --locked -p deadlib-render-backend-directx --example rhythm_directx -- --visible --fps 240 --frames 12000 --capture
cargo run --release --locked -p deadlib-render-backend-directx --example rhythm_directx -- --visible --fps 480 --frames 9600
cargo run --release --locked -p deadlib-render-backend-directx --example rhythm_directx -- --visible --fps 0 --frames 12000
cargo test --release --locked -p deadlib-render-backend-directx --test gpu -- --ignored --nocapture
```

Omit '--visible' for a real offscreen Direct3D target (not a hidden
window). '--capture' performs pixel, suspension/restore, resize, VSync
configuration and recreation checks before measurement. '--capture-after' verifies a fresh capture after
pressure. Fractional rates such as 239.76 are supported.
'--capture-out path.rgba' writes the fixed-time synthetic reference.

Experiments:

- '--fl10' forces feature level 10.0 on the installed GPU; '--warp'
  explicitly requests Microsoft's software device.
- '--swap auto|flip|sequential|blit'; '--no-waitable', '--no-tear',
  '--blocking', '--vsync', '--latency 1|2|3', '--buffers 2|3'.
  The actual capabilities are printed, including fallbacks. Legacy blit
  can block in Present and does not support the modern tearing/waitable
  flags.
- '--upload discard|no-overwrite|update', '--geometry indexed|strip',
  '--fence query|native|auto' (explicit diagnostic; query is the default).
  WRITE_NO_OVERWRITE is only used after complete retirement of that slot.
  Microsoft's [Map flag specification](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_map_flag)
  disallows combining DO_NOT_WAIT with WRITE_DISCARD/NO_OVERWRITE;
  this renderer does not use that invalid combination.
- '--slots 1|2|3', '--sprites N', '--width N', '--height N',
  '--warmup N', '--budget-us N', '--spin-us N', '--gpu-timing'.
  GPU timing uses retired timestamp/disjoint queries and is opt-in.
- '--debug' requests the D3D11 debug layer if installed.

The standalone renderer reports all attempts, accepted submissions,
reason-specific deferrals, cadence misses, wait/upload/record/present
tails, actual accepted intervals and Rust allocations. The timed path
does not read back screenshots or block for GPU timestamp results.
An accepted Present is not proof that physical display scanout happened.
The API remains separate from the application's audio clock and judgments.

## Reproducible shaders and native comparison

The checked-in DXBC was generated from 'shaders/sprite.hlsl' and 'shaders/scene.hlsl' with the
Windows SDK 10.0.26100.0 'fxc.exe', '/O3 /Ges', vs_4_0/ps_4_0.
Only developers regenerating shaders need the SDK compiler:

```powershell
.\crates\deadlib-render-backend-directx\tools\compile_shaders.ps1 -Fxc 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe'
```

The optional A/B harness builds OUTSIDE the independent crate, under
'target/directx-preview-ab'. It uses the integrated OpenGL backend,
the standalone GL renderer and this Direct3D path in the same executable,
with a shared window size, atlas, scene generator and absolute
scheduler. The native GL producer record conversion runs outside the
reported draw timing, just as in the earlier OpenGL preview experiment.

```powershell
python crates/deadlib-render-backend-directx/tools/compare_native.py
$env:DEADLIB_DX_VISIBLE='1'
.\target\directx-preview-ab\directx-preview-ab.exe native 2400 240 1000 2 auto immediate -
.\target\directx-preview-ab\directx-preview-ab.exe gl 2400 240 1000 2 auto immediate -
.\target\directx-preview-ab\directx-preview-ab.exe dx 2400 240 1000 2 auto immediate -
```

For a fixed-time capture, replace the final '-' with a .rgba path.
Reproduction and measured design decisions are documented in
[the initial performance report](../../docs/performance/2026-12-09-directx-deadline-preview.md).

## Full ordered scene (second pass)

Use `scene::SceneRenderer` for the full scene, rather than the compact
atlas `Renderer`. It borrows typed sprite, colored-mesh, textured-mesh,
instance, camera and update slices from the producer. All passes share
the streams and preserve authored draw order. It reuses persistent
per-slot streaming buffers and the original bounded presentation path.

- Static shader/state objects, indexed instancing and cached bindings;
  no shader compilation, state-object creation, sorting or Rust heap
  allocation in a warmed frame.
- Constant-buffer ranges where supported, with a small-buffer fallback
  on D3D11.0. Camera matrices are uploaded once per slot and bind by
  index when they change.
- Generation-checked image IDs, append-only retained geometry, RGBA and
  planar YUV420 updates and optional driver-generated RGBA mipmaps.
- All five blends, six independent depth policies, masks, edge fades,
  local offsets, sphere/reflection materials and sampler overrides.
- Ordered RGBA8/RGBA16F Lua targets with optional D16 depth, preserved
  color/depth, independent viewports, opaque targets, defined initial
  contents and explicit SRV unbinding before switching attachments.
  The main surface stays opaque like the existing OpenGL renderer.
- Validate before admitting a frame. A pre-recording defer consumes no
  updates; a busy Present after recording may have applied the updates
  and targets without presenting them. Use `prepare_frame` before
  sampling the scene/audio epoch for late admission.

The developer-only A/B host uses actual render-core fixtures with
the existing OpenGL renderer as the reference (the former legacy
DirectX alias). Cross-API main framebuffer comparisons allow at most
two 8-bit channel levels of raster/filter/blend rounding difference;
the AFT fixture requires exact equality, and alpha must be exact in both.
OpenGL itself stores only base-level textures; mipmap correctness
has its own real-device test.

~~~powershell
python crates/deadlib-render-backend-directx/tools/compare_native.py scene
$exe = 'target/directx-scene-ab/directx-scene-ab.exe'
foreach ($case in 'pixels','full-pixels','aft-pixels') {
    & $exe native $case 0 0 no-pressure "target/directx-scene-ab/native-$case" auto auto
    & $exe preview $case 0 0 no-pressure "target/directx-scene-ab/dx-$case" auto auto
}
python crates/deadlib-render-backend-directx/tools/compare_pixels.py
& $exe native full-bench 2400 480 no-pressure - auto auto
& $exe preview full-bench 2400 480 no-pressure - auto auto
& $exe native full-bench 6000 0 no-pressure - auto auto
& $exe preview full-bench 6000 0 no-pressure - auto auto
cargo test --release --locked -p deadlib-render-backend-directx --test scene_gpu -- --ignored --test-threads=1
~~~

The final two arguments choose camera/geometry and stream-upload variants
(`auto`, `small`, `fl10-small`, `strip`; `auto`, `no-overwrite`,
`update`). `DEADLIB_DX_SCENE_SLOTS=3` is a diagnostic alternative.
The standalone checks are retained alongside the real facade tests.
More hardware and longer gameplay sessions remain necessary before
ever considering a default renderer change.

See [the second-pass performance report](../../docs/performance/2026-12-09-directx-deadline-preview-scene.md).

## Deadsync integration

Select **DirectX** under the graphics options, or set
`VideoRenderer=DirectX` in the local configuration. Only the
Windows x64/x86 (non-win7) build exposes this choice. Driver capability
checks choose the actual D3D feature level, flip/discard mode and
retirement mechanism. `Vsync=1` uses interval-one present;
`PresentModePolicy=immediate` with VSync off requests tearing where
supported. Mailbox uses interval zero without requesting tearing.
On a waitable, nonblocking swap chain, the renderer polls DXGI before
recording. If the queue is busy, it renders into one reusable RGBA8
texture and polls again after recording. If a slot opened during the
draw, it copies the scene to the back buffer and presents it. If the
queue stays busy, the next frame replaces that image. Gameplay
and rendering can run faster than refresh even when the compositor
accepts only one frame per refresh. Screenshot requests stay pending
until DXGI accepts a frame.

The application's render facade directly consumes borrowed engine-record
streams where possible, reuses graph scratch, grows vertex/camera stores
and texture slots at new high-water marks, and consumes borrowed texture
updates on the owning thread. The measured application path uses
WRITE_NO_OVERWRITE after complete slot retirement, including camera
ranges when the driver supports it. Retained model vertices occupy
never-overwritten ranges in a bounded pre-warmed arena, with one
batched append upload for newly encountered meshes instead of one
driver allocation per mesh. Mailbox allows up to 16 ms for GPU upload
slot retirement. The two DXGI queue checks use zero-timeout polls.
The audio and game clocks are unchanged. A submitted
frame or retired GPU query does not imply displayed scanout.

To exercise the production facade with the deterministic scene fixture:

~~~powershell
python crates/deadlib-render-backend-directx/tools/compare_native.py facade
$exe = 'target/directx-facade-ab/directx-facade-ab.exe'
& $exe facade-preview lifecycle 0 0 no-pressure - auto auto
foreach ($case in 'pixels','full-pixels','aft-pixels') {
    & $exe facade-native $case 0 0 no-pressure "target/directx-facade-ab/native-$case" auto auto
    & $exe facade-preview $case 0 0 no-pressure "target/directx-facade-ab/dx-$case" auto auto
}
python crates/deadlib-render-backend-directx/tools/compare_pixels.py target/directx-facade-ab
& $exe facade-native full-bench 2400 480 no-pressure - auto auto
& $exe facade-preview full-bench 2400 480 no-pressure - auto auto
~~~

See [the integration and actual gameplay measurements](../../docs/performance/2026-12-09-directx-deadline-preview-integration.md).
