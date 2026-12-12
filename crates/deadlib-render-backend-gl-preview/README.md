# Native OpenGL renderer

Select **OpenGL** in Graphics options or set `VideoRenderer=OpenGL`.
The scene renderer has zero Cargo dependencies. It loads commands from the
current context and compiles the checked-in shaders once at initialization.

- Windows (including Windows 7) uses the WGL driver's compatibility context.
  Desktop GL 3.3+ enables the instanced path automatically. Older drivers
  without WGL swap control keep their default swap interval.
- Linux and BSD use EGL on X11 or Wayland. EGL tries desktop GL 3.3 core,
  then GLES 3.0, then a backwards-compatible desktop context.
- macOS tries the 4.1 core profile and falls back to the legacy 2.1 profile.

`scene::SceneRenderer::new_current` accepts desktop GL 2.1+ or GLES 3.0+.
GLES uses instanced draws, fenced slots and GLSL ES 3.00. Desktop GL below
3.3 uses GLSL 1.20, per-instance uniforms and driver-synchronized uploads.
Offscreen passes on GL 2.1 require ARB or EXT framebuffer objects. Drivers
without renderable half-float textures use RGBA8 for those targets.

The standalone compact atlas example uses `Renderer` and still requires
desktop GL 3.3+. Its Windows options are described below.

## Try it

From the repository root on Windows:

```powershell
cargo run --release --offline --locked -p deadlib-render-backend-gl-preview --example rhythm_gl_preview -- --visible --fps 240 --frames 12000 --slots 2 --capture
```

The demo draws 1,000 animated, alpha-blended textured quads through one atlas.
It's an original synthetic rhythm workload, not actual gameplay. Animating
from elapsed time instead of the count of successful swaps means a missed
render never changes the animation clock.

- `--fps 0` uncaps requests; fractional rates such as `239.76` are supported.
- `--slots 1|2|3` bounds GPU upload slots. Two are the default.
- `--upload auto|persistent|subdata|mapped|orphan` compares upload strategies.
  Auto uses coherent persistent mapping only if GL 4.4 or
  `GL_ARB_buffer_storage` advertises it, otherwise fixed-store SubData.
- `--vsync` uses swap interval one; the default is interval zero. OpenGL does
  not provide a universal portable mailbox mode.
- `--sprites N --width N --height N --frames N --warmup N` control the workload.
- `--budget-us N` limits explicitly requested fence waiting relative to the
  absolute tick. `--spin-us N` chooses the fine-spin part of the host cadence.
- `--gpu-timing` opts into GPU elapsed-time queries; retire/read them only
  after the corresponding slot fence and only when a result is available.
- `--capture` runs actual GPU readback checks for UV direction, alpha blend
  order, variable counts, cleared frames, all slot lifetimes and resize.
- `--trace path.csv` reserves frame trace storage up front, then writes it
  after the measurement. The trace includes attempted/accepted frames,
  missed cadence ticks, wake delay, upload, record, fence wait, swap and GPU
  time. Rust allocations/reallocations during measurement are reported.
- Omit `--visible` for a hidden-window CPU/GPU/driver comparison. It is not
  evidence of actual physical-display pacing. `--topmost` is a diagnostic
  option for the visible Win32 window without changing keyboard focus.

## Presentation experiments (second pass)

The default remains ordinary WGL exchange swap, interval zero, the original
host scheduling path. Diagnostics and optional policies let us compare
other configurations without altering the existing behavior:

```powershell
# Inspect real WGL extensions, selected pixel format, actual swap interval,
# compatible native formats, optional OML counters and DWM QPC reference.
.\target\release\examples\rhythm_gl_preview.exe --visible --probe
# Explicit GL 3.3 core profile and the nonpersistent older-driver upload path.
.\target\release\examples\rhythm_gl_preview.exe --profile core --upload subdata --capture --fps 240 --frames 1200
# Driver-timed late sampling, opt in only; requires NV_delay_before_swap.
.\target\release\examples\rhythm_gl_preview.exe --visible --fps 0 --vsync --late-us 2500 --frames 4800
# Optional retained Windows high-resolution timer (no global timer changes).
.\target\release\examples\rhythm_gl_preview.exe --visible --fps 240 --wait reusable --frames 4800
# Experiment with a global compositor-clock phase and bounded slewing.
.\target\release\examples\rhythm_gl_preview.exe --visible --fps 240 --dwm-phase-us 1000 --dwm-resample-frames 120 --trace target/gl-phase.csv
```

- `--profile compatibility|core`, `--pixel-format N` (native IDs are
  driver/adapter specific, must be accelerated RGB8 and double buffered).
- `--adaptive` requests swap interval -1 only with `WGL_EXT_swap_control_tear`;
  this may tear on late frames. `--late-us` requires uncapped host cadence
  with synchronized swaps, and is a driver-side blocking wait before taking
  the newest scene sample. Moving the wait is not a throughput gain.
- `--wait standard|reusable|spin` selects the host deadline waiter. Reusable
  mode retains one high-resolution kernel timer on supported Windows,
  otherwise falls back to the preexisting sleep path. Spin-only can consume
  a full CPU core. Timer-only benchmark: `cargo run --release --offline
  --locked -p deadlib-render-backend-gl-preview --example gl_wait_bench -- reusable 8000 1000 0`.
- `--dwm-phase-us N` aligns the rational cadence to a primary-monitor DWM
  reference. Requires a visible window, interval zero and a requested FPS
  rate close to refresh. `--dwm-resample-frames N` optionally samples in
  slack and applies small phase corrections; the default is no resampling.
  A DWM timestamp is global composition information, **not confirmation of
  a GL frame's physical scanout**. It never changes audio or judgments.
- `--capture-out path.rgba` writes the fixed-time reference image and exits.

The tested DXGI interop prototype was **rejected** (unsafe-to-assume flip
buffer identity, and slower total frame time for the correct copy path).
No D3D binding or presentation code is retained. Read the
[second-pass presentation report](../../docs/performance/2026-12-09-opengl-deadline-preview-presentation.md)
for capability results, measured alternatives and why they were not enabled
by default.

## Design choices

| Decision | Reason |
| --- | --- |
| Optional GL 4.4 / ARB buffer storage | Use persistent mapping when available. |
| Render-thread-owned context | No inter-thread GL locks, context switching, hidden work queue or lifetime ambiguity. The renderer is not Send/Sync. |
| Immutable atlas, one program, one indexed batch | Maintain order for translucent sprites, eliminate per-object state changes and draw calls, and amortize shader and driver overhead. |
| Compact 48-byte instance (vs 100-byte full native sprite contract) | Only upload the data needed for this deliberately narrow axis-aligned RGBA workload. Keep 4 indexed vertices per sprite and use vertex ID for static geometry. |
| One to three preallocated upload slots, normally two | Allow CPU/GPU overlap, but limit submitted GPU work and reuse a slot only after its fence signals. WSI/display buffering is separate and driver controlled. |
| Persistent coherent mapping, fixed-store fallback | No per-frame buffer creation; this removes avoidable allocation/renaming and mapping calls. SubData writes only a retired buffer on older drivers. Other strategies are explicit comparisons. |
| Fence retirement instead of full-context finish | No usual `glFinish` after swap; request at most the remaining time budget with `glClientWaitSync`. If still busy, report a deferred frame without touching the slot or submitting stale work. |
| Static blend/program/texture/VAO state | Initialize and validate once; avoid restoring state, repeated texture binds, per-draw shader uniforms and redundant depth clears in this depth-free pass. |
| Absolute rational host cadence | Never advance time relative to the previous swap. Count missed ticks explicitly; a caller can keep input/audio/animation independent of the renderer. |
| Separate instrumentation and lifecycle | No screenshot, shader compile, allocation, GPU timestamp result blocking, or device-wide wait on the ordinary draw path. Resizing/teardown/readback are explicit. |

The coherent mapping and fence lifetime contracts follow the Khronos
[ARB_buffer_storage extension](https://registry.khronos.org/OpenGL/extensions/ARB/ARB_buffer_storage.txt)
and [OpenGL synchronization specification](https://registry.khronos.org/OpenGL/specs/gl/glspec46.core.pdf).
A driver may still allocate internally for sync objects, command submission,
texture paging, and swap. A fence protects the last GPU access to a slot;
it does not establish display scanout or promise that SwapBuffers is bounded.

**No general-purpose OS/driver can guarantee zero stutters.** Requested
client waits can be bounded, but driver calls, GPU scheduling, compositor,
OS time slices, and scanout can overrun a deadline. Track the entire frame
interval distribution and missed/deferred ticks, not just average FPS.
An accepted swap is not a measured screen update. The demo uses the native
monotonic host clock; the game would continue sampling its own device/audio
clock and project the latest song scene into this renderer.

## Checking compatibility on Linux

Run the integrated scene fixtures from the repository root on Mesa with an
X11 or Wayland display. The overrides apply only to these test processes.
The `baseline` build omits the Windows-only standalone host.

```bash
python3 crates/deadlib-render-backend-gl-preview/tools/compare_native.py scene baseline
exe=target/release/gl-preview-scene-ab
for task in pixels full-pixels aft-pixels; do
    out=target/gl-comparison/$task
    LIBGL_ALWAYS_SOFTWARE=1 "$exe" facade-preview "$task" 0 0 pressure "$out/desktop"
    LIBGL_ALWAYS_SOFTWARE=1 MESA_GL_VERSION_OVERRIDE=2.1 MESA_GLES_VERSION_OVERRIDE=3.0 \
        "$exe" facade-preview "$task" 0 0 pressure "$out/es"
    LIBGL_ALWAYS_SOFTWARE=1 MESA_GL_VERSION_OVERRIDE=2.1 MESA_GLSL_VERSION_OVERRIDE=120 \
        MESA_GLES_VERSION_OVERRIDE=2.0 "$exe" facade-preview "$task" 0 0 pressure "$out/gl21"
    diff -qr "$out/desktop" "$out/es"
    diff -qr "$out/desktop" "$out/gl21"
done
```

## Verification and A/B

The tools use `native` for the integrated backend and `preview` for the
standalone renderer. Both use the same OpenGL implementation.

```powershell
cargo test --release --offline --locked -p deadlib-render-backend-gl-preview
cargo clippy --offline --locked -p deadlib-render-backend-gl-preview --all-targets -- -D warnings
cargo tree --offline --locked -p deadlib-render-backend-gl-preview -e all
python crates/deadlib-render-backend-gl-preview/tools/compare_native.py
# backend, measured frames, fps (0 uncapped), preview slots, sprites,
# upload strategy, native pressure policy, swap interval, optional RGBA output
$env:DEADLIB_GL_VISIBLE = '1'
target/release/gl-preview-ab.exe native 4800 240 2 1000 auto pressure immediate -
target/release/gl-preview-ab.exe preview 4800 240 2 1000 persistent pressure immediate -
target/release/gl-preview-ab.exe preview 4800 240 2 1000 subdata pressure immediate -
target/release/gl-preview-ab.exe native 4800 240 2 1000 auto no-pressure immediate -
Remove-Item Env:DEADLIB_GL_VISIBLE
# Fixed-time readbacks are comparable byte for byte.
target/release/gl-preview-ab.exe native 1 0 2 1000 auto pressure immediate target/native-gl.rgba
target/release/gl-preview-ab.exe preview 1 0 2 1000 persistent pressure immediate target/preview-gl.rgba
Get-FileHash target/native-gl.rgba,target/preview-gl.rgba
```

The A/B tool is built in `target/gl-preview-ab`, not a dependency of the
preview. `pressure` controls the native renderer's existing glFinish policy;
the preview always uses bounded slots instead. The standalone tool can
also use `vsync` in place of `immediate`. See the
[performance report](../../docs/performance/2026-12-09-opengl-deadline-preview.md)
for hardware, benchmark results and tradeoffs.

## Ordered scene renderer (third pass)

`scene::SceneRenderer` is a second entry point, alongside the original
compact `Renderer`. It accepts full 100-byte native-shaped sprite records,
24-byte colored triangle vertices, column-major camera matrices, and ordered
sprite/mesh runs. It covers rotations, local offsets and rotation, UV
transforms, texture masks, edge fades, all five native blend modes, multiple
textures, RGBA and planar YUV420 video with changing conversion coefficients,
nearest/linear sampling, and clamp/repeat wrapping. The caller supplies a
bounded list of full-image dynamic updates per frame. Invalid and deferred
frames do not mutate texture contents. Missing camera indices use the default
projection. A generation-checked texture arena rejects deleted handles.

There is no per-frame Rust allocation in the steady-state renderer. Vertex
stores and optional texture versions are bounded by the slot count. On
supported GL implementations base-instance draws avoid changing attribute
pointers; the GL 3.3 fallback adjusts only the selected VAO's attribute base.
Neither path reorders translucent draws.

To compare against the existing native GL backend on real hardware, build
the optional scratch tool (outside this crate's dependency graph):

```powershell
python crates/deadlib-render-backend-gl-preview/tools/compare_native.py scene
# backend, task, frames, fps, native pressure, capture dir, texture versions, upload
$exe = 'target/release/gl-preview-scene-ab.exe'
& $exe native pixels 0 0 pressure target/gl-scene-native
& $exe preview pixels 0 0 pressure target/gl-scene-preview single auto
& $exe native bench 4800 240 pressure - single auto
& $exe preview bench 4800 240 pressure - single auto
# Actual 3.3 core and the non-base-instance/non-persistent fallback
$env:DEADLIB_GL_SCENE_CORE = '1'
$env:DEADLIB_GL_SCENE_LEGACY_BASE = '1'
& $exe preview pixels 0 0 pressure target/gl-scene-core single subdata
Remove-Item Env:DEADLIB_GL_SCENE_CORE, Env:DEADLIB_GL_SCENE_LEGACY_BASE
```

The tool covers 168 complete 96x96 RGBA captures, including repeated video
updates and retained images. Compare corresponding files byte for byte.
The visible benchmark is a 960x540 application-shaped workload using the
actual engine record layouts, 1,025 sprites, 73 ordered operations, and
640x360 YUV420 plus 4x4 RGBA updates on 75% of frames. It is not complete
DeadSync gameplay. The [third-pass report](../../docs/performance/2026-12-09-opengl-deadline-preview-scene.md)
records measured alternatives and remaining limits.

## Textured models and Lua ActorFrameTexture (fourth pass)

The ordered scene API now includes `TexturedVertex` (60 bytes),
`TexturedInstance` (184 bytes), and `TexturedRun` with the same model transform,
material/tint, culling, mask, sphere texture generation, additive material,
UV shifts and all six depth states as native GL. Immutable geometry can be
registered with `retain_geometry` and referenced by `Geometry::Retained`;
transient geometry uses a fence-protected stream. All pass ranges refer to
shared per-frame streams, so the renderer can upload each data class once
and never orphan or overwrite a range between attachment passes.

`OffscreenPass` describes an ordered AFT attachment and its local cameras and
ops: RGBA8 / RGBA16F, alpha-vs-opaque storage, optional 16-bit depth, padded
viewports and preservation. Earlier targets and retained inactive targets can
be sampled by subsequent draws; forward references to new attachments start
with zeroed color. The OpenGL stream provides ordering. No CPU finish or
per-frame FBO recreation is required; `prepare_targets` can create or resize
attachments before gameplay. Direct sampling from the same attached texture
is rejected (undefined GL feedback); ordered cross-target history and
preserve are supported. Missing target references skip that draw or fall back
to the primary material for an additive sample, as in native GL.

```powershell
python crates/deadlib-render-backend-gl-preview/tools/compare_native.py scene
$exe = 'target/release/gl-preview-scene-ab.exe'
& $exe native full-pixels 0 0 pressure target/gl-model-native
& $exe preview full-pixels 0 0 pressure target/gl-model-preview single auto
& $exe native aft-pixels 0 0 pressure target/gl-aft-native
& $exe preview aft-pixels 0 0 pressure target/gl-aft-preview single auto
& $exe native full-bench 4800 240 no-pressure - single auto
& $exe preview full-bench 4800 240 no-pressure - single auto
& $exe native full-bench 4800 0 no-pressure - single auto
& $exe preview full-bench 4800 0 no-pressure - single auto
```

The full suite is 168 textured-material captures, 540 sequenced AFT captures,
and the previous 168 captures. The benchmark adds a three-target graph and
textured meshes to the previous 960x540 mixed workload. See the
[fourth-pass report](../../docs/performance/2026-12-09-opengl-deadline-preview-aft.md)
for timing and remaining integration constraints.

## DeadSync integration (fifth pass)

The `deadlib-render` facade connects the scene renderer to DeadSync.
It borrows checked engine-layout streams, caches retained models, and
reuses scratch storage for the ordered multi-pass graph. Existing RGBA/YUV
asset uploads, texture replacement/retirement, surface resize, projection,
VSync and screenshots use the same scene renderer. On GL 3.3+ and GLES 3
it uses Single dynamic textures and two fenced slots. A busy slot has a
2 ms wait budget and can defer the frame without changing the game/audio
clock. Pending screenshot requests survive deferral. Real frame traces include `present_deferred_frames`
(and bit 5 of CSV `flags`). SwapBuffers and driver calls may still block;
OpenGL has no portable true mailbox presentation, so the bounded-slot policy
replaces the native full-context pressure wait in both unsynchronized modes.

Initial capacities are warmed at construction and grow geometrically only on
high-water misses, including texture handles and graph size. GPU stream growth
waits for outstanding reads and replaces storage at that exceptional boundary.
Normal rendering does not allocate or grow.

```powershell
python crates/deadlib-render-backend-gl-preview/tools/compare_native.py facade
$exe = 'target/release/gl-preview-facade-ab.exe'
& $exe preview aft-pixels 0 0 pressure target/gl-standalone
& $exe facade-preview aft-pixels 0 0 pressure target/gl-facade-preview
& $exe preview full-bench 4800 240 no-pressure - single auto
& $exe facade-preview full-bench 4800 240 no-pressure - single auto
```

See the [integration report](../../docs/performance/2026-12-09-opengl-preview-integration.md)
for facade parity, workload measurements, and actual application smoke tests.
