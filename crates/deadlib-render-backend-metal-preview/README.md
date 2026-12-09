# Metal deadline preview

Experimental, **zero Cargo dependencies** native Metal renderer for macOS.
This is a separate crate; it is not yet a Deadsync backend selection, and it
does not change the existing Metal backend.

## Compact sprite path

Ordered, instanced RGBA sprite runs from one immutable atlas, with the native
100-byte instance layout, camera selection/fallback, rotation, UV transforms,
local offsets, edge fades, texture masking and all five native blend modes.
Nearest/linear and clamp/repeat samplers; BGRA8 render targets; optional RGBA
readback. Offscreen and existing-NSView entry points, plus a small standalone
AppKit host. The full scene path is described below.

## Design

- Direct, typed Objective-C ABI calls and cached selectors; no metal-rs,
  objc, window, math or other Cargo dependency.
- Precompile the shader and five pipeline states; preallocate and touch
  bounded upload storage. Use CPU-visible buffers and a private immutable
  atlas; no Rust heap allocations in the measured warm draw path.
- Two upload slots by default in the compact path, independent of three CAMetalLayer drawables.
  Never overwrite an in-flight store. Wait only until the caller's slot reuse
  deadline; report deferral rather than queueing increasingly old scenes.
- Acquire the drawable late, use one command buffer/render encoder per frame,
  cache per-run bindings, and avoid attaching/clearing a depth surface for
  sprite-only draws. Framebuffer-only drawables by default; synchronous
  readback is explicitly opt-in and outside the timed path.
- Non-indexed instanced geometry is the tested default on Intel HD 5000;
  indexed quads remain selectable for other GPUs. No output approximations.
- Rational absolute cadence, staged Mach waits and a small final spin to
  reduce OS timer coalescing. Rendering samples caller-owned time; it never
  advances the song/audio clock or shifts the schedule after a late tick.
- Record CPU wait/upload/acquire/record/submit times and optional retired GPU
  duration. Submitted command IDs are not scanout timestamps.

Important: Metal driver/WindowServer calls (especially nextDrawable) may still
block despite a slot deadline. No backend can guarantee zero stutter under
OS scheduling, compositor stalls or device failure. Do not flood the drawable
queue just to maximize uncapped FPS. The initial demo targets 240 Hz, not a
universal hardware cap; choose a tested cadence for each configuration.

## Try it on macOS

From the repository root:

    cargo run --release -p deadlib-render-backend-metal-preview --example rhythm_metal_preview -- --smoke
    cargo run --release -p deadlib-render-backend-metal-preview --example rhythm_metal_preview -- --visible --smoke
    cargo run --release -p deadlib-render-backend-metal-preview --example rhythm_metal_preview -- --visible --fps 240 --frames 2400 --gpu-timing

Use --indexed, --slots 1|2|3, --vsync, --spin or --fps 0 (uncapped diagnostic).
The visible demo warms the pipeline and actual drawable pool before timing.
The timer test accepts --timer-only, --std-sleep, --spin-us, --fps, --frames.

## Native A/B

The optional tools build an independent test application with the actual
existing Metal backend and preview, not a dependency of this crate.

    python3 crates/deadlib-render-backend-metal-preview/tools/compare_native.py baseline
    python3 crates/deadlib-render-backend-metal-preview/tools/compare_native.py
    cd target/metal-preview-ab
    ./baseline native pixels 0 0 1000 1 no-pressure immediate native-pixels 2 indexed
    ./candidate preview pixels 0 0 1000 1 no-pressure immediate preview-pixels 2 nonindexed
    python3 ../../crates/deadlib-render-backend-metal-preview/tools/compare_native.py compare native-pixels preview-pixels

    DEADLIB_METAL_STAGED_PACE=1 ./candidate native bench 3600 240 1000 1 no-pressure immediate - 2 indexed
    DEADLIB_METAL_STAGED_PACE=1 ./candidate preview bench 3600 240 1000 1 no-pressure immediate - 2 nonindexed

Both modes use the same absolute scheduler when the environment flag is set.
The native backend always uses its original three-slot policy; the last two
arguments only configure the preview. The initial benchmark report lives in
docs/performance/2026-12-09-metal-deadline-preview.md.

See Apple's Metal Best Practices [command buffers](https://developer.apple.com/library/archive/documentation/3DDrawing/Conceptual/MTLBestPracticesGuide/CommandBuffers.html),
[triple buffering](https://developer.apple.com/library/archive/documentation/3DDrawing/Conceptual/MTLBestPracticesGuide/TripleBuffering.html),
and [drawable acquisition](https://developer.apple.com/documentation/quartzcore/cametallayer/nextdrawable%28%29?changes=_2_2&language=objc).

## Full ordered scene path (second pass)

Use `scene::SceneRenderer` and `scene::SceneFrame` for the application-shaped
scene API. The producer supplies painter-ordered operations and shared typed
geometry streams, including:

- Multiple generation-checked RGBA and planar YUV420 images, authored mipmaps
  and every native per-run filtering/addressing override.
- Reusable slot-local staging for batched texture updates in the frame command
  itself; untouched images retain their latest submitted contents.
- Colored triangles, transient/retained textured meshes, reflection/additive
  materials, UV transforms, all depth modes and in-pass depth clears.
- Ordered offscreen passes, alpha/no-alpha blending, preservation, chained
  target references and explicit prewarming of target resources.
- Adaptive quad geometry (non-indexed for ordinary frames; indexed for
  offscreen-composed frames on the Intel test GPU). Both paths are compiled
  before drawing; set `SceneConfig::adaptive_geometry = false` to force
  `surface.geometry`.

The current native Metal backend ignores AFT float-color/viewport/depth
requests: it uses BGRA8, the full backing extent and fresh depth each pass.
The preview keeps those native semantics. Unlike uninitialized private
allocation contents, a new forward-referenced target has a defined clear
color. Other invalid (including self-sampling) and deferred frames leave
texture updates unapplied. The existing Deadsync renderer is still unchanged.

Actual scene A/B and GPU lifecycle tests, on macOS:

    cargo test --release -p deadlib-render-backend-metal-preview --test scene_gpu -- --ignored
    python3 crates/deadlib-render-backend-metal-preview/tools/compare_native.py scene baseline
    python3 crates/deadlib-render-backend-metal-preview/tools/compare_native.py scene
    cd target/metal-preview-ab
    ./scene-baseline native full-pixels 0 0 native-full
    ./scene-candidate preview full-pixels 0 0 preview-full
    python3 ../../crates/deadlib-render-backend-metal-preview/tools/compare_native.py compare native-full preview-full
    ./scene-baseline native full-bench 2400 240 -
    DEADLIB_METAL_SCENE_BUDGET_US=2800 ./scene-candidate preview full-bench 2400 240 -

The same host accepts pixels (mixed/video), mip-pixels, aft-pixels, bench
and full-bench. Set DEADLIB_METAL_SCENE_INDEXED or
DEADLIB_METAL_SCENE_NONINDEXED to force a geometry mode, and
DEADLIB_METAL_SCENE_SLOTS=1|2|3 to sweep slot counts (scene default: three). Only external A/B tools
depend on the native backend and engine records. The preview crate itself
still has no dependencies. See docs/performance/2026-12-09-metal-deadline-preview-scene.md.

## Presentation isolation (third pass)

The conservative default is AcquireMode::Direct (unchanged late
nextDrawable). AcquireMode::Demand moves that potentially long OS call
onto a single persistent acquisition worker. The worker delivers one
drawable at most, never a queue of frame data. When unavailable, a draw
can defer at the caller's deadline; the next draw can use fresh song time.

For paced rendering, request just in time before the absolute target.
On the test Intel GPU a 250 us lead worked well, with an upload-slot
readiness guard inside prepare_drawable. Example (the caller still owns
the song clock and samples current scene data):

    let tick = cadence.next(Instant::now());
    Cadence::wait(tick.target - Duration::from_micros(250), Duration::from_micros(350));
    renderer.prepare_drawable();
    Cadence::wait(tick.target, Duration::from_micros(250));
    // Sample current scene/audio time here.
    renderer.draw(&frame, tick.target + reuse_budget, false)?;

A worker requires the layer's native timeout capability. Resize, VSync
changes, explicit wait-idle and shutdown drain the worker first; those
cold operations can still wait on the OS. Other GPU/driver calls and
OS scheduling are not hard real-time. The immediate-after-submit
prefetch experiment was removed because its prolonged drawable hold
produced worse gaps on the Intel driver.

FrameReport exposes native worker duration and ready hold separately
from render-thread acquisition. Enable Config::present_feedback only
when collecting presentation timing; drain poll_presented into a
caller-owned slice. Core Animation may return no displayed timestamp.
Never interpret GPU completion or the registration timestamp as display
time. The tested remote Mac emitted callback events but no nonzero
presentedTime, so physical display timing remains unverified.

Test on macOS:

    cargo run --release -p deadlib-render-backend-metal-preview --example presentation_probe -- direct 1200
    cargo run --release -p deadlib-render-backend-metal-preview --example presentation_probe -- demand 1200

For the scene A/B, set DEADLIB_METAL_ACQUIRE=demand and
DEADLIB_METAL_SCENE_LEAD_US=250; use DEADLIB_METAL_SCENE_BUDGET_US=2800
for the 240 Hz composed workload and DEADLIB_METAL_PRESENT_FEEDBACK=1
only for diagnostic runs. The A/B host can enable VSync with
DEADLIB_METAL_VSYNC=1. See the presentation performance report for
the actual driver stalls, capped results and rejected strategies.
## Deadsync integration

On macOS select **Metal (Preview)** in Graphics > Video Renderer (or
`VideoRenderer=Metal (Preview)` in the INI). The existing Metal renderer
and existing preferences remain available. The facade uses three stream
slots, a three-drawable layer and demand acquisition. It requests a drawable
before screen composition and gives GPU-slot/drawable waits a 2 ms budget
after bridge preparation; when unavailable it defers that draw instead of
queueing obsolete scenes. The application's existing frame cap, VSync switch,
song clock and audio path are unchanged. Uncapped rendering is not a fixed
240 Hz mode. GPU retirement, not physical scanout, is reported in engine stats.

The facade grows stream/texture arenas only at a new high-water mark. Assets
and externally arriving RGBA/YUV updates are copied into owned, reusable Metal
staging, coalesced by generation-checked texture ID, and transferred before
the next accepted scene in the same command buffer. Deferred draws keep
queued updates and screenshot requests; stale handles cannot alter replacement
images. Initial asset admission flushes cold batches instead of synchronizing
each texture individually. Screenshots use the same readable drawable policy
as native Metal, not the standalone framebuffer-only benchmark configuration.

The developer facade A/B uses the same producer fixtures and the public
`deadlib-render::Backend` for both renderers:

    python3 crates/deadlib-render-backend-metal-preview/tools/compare_native.py facade
    cd target/metal-preview-ab
    ./facade-candidate facade-preview lifecycle
    ./facade-candidate facade-native full-pixels 0 0 native-full
    ./facade-candidate facade-preview full-pixels 0 0 preview-full
    python3 ../../crates/deadlib-render-backend-metal-preview/tools/compare_native.py compare native-full preview-full
    DEADLIB_METAL_SCENE_LEAD_US=250 ./facade-candidate facade-native full-bench 2400 240
    DEADLIB_METAL_SCENE_LEAD_US=250 ./facade-candidate facade-preview full-bench 2400 240

The facade host includes the engine bridge, asset update calls and real
drawable acquisition in the measurement, and counts Rust heap allocations
within backend calls. The standalone low-level library remains free of
Cargo dependencies.
