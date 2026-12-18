# Vulkan (Preview): first DeadSync integration

> **Current renderer.** This report compares the two choices available in
> v0.6.1641. In v0.6.1698, Vulkan automatically enabled Preview presentation
> on supported systems. The [Vulkan backend](../../crates/deadlib-render-backend-vulkan/)
> now uses the original v0.6.1641 standard swapchain policy. Use the
> v0.6.1641 tag to reproduce the original comparison.

## Scope

The graphics options and `VideoRenderer` setting now accept `Vulkan (Preview)`.
The established `Vulkan` choice stays the default where Vulkan was previously
preferred; the existing retired renderer aliases still select standard Vulkan.
The preview is available on the same targets as native Vulkan (not 32-bit or
Windows 7). It uses `deadlib-render-backend-vulkan-preview::interop` for
capability negotiation and modern swapchain policy while retaining the existing
scene renderer, uploads, shaders, textures, render targets and screenshot path.
This is not yet a replacement of the full scene renderer by the standalone
zero-dependency sprite experiment. It does not change the audio clock, game
clock, judgment timing, or visual projection of song time.

When the instance, device and surface support Vulkan present ID 2 and present
timing revision 3 (including the calibrated timestamps dependency), the
preview enables the two modern swapchain creation flags. It uses at least
three WSI images, subject to surface limits, and up to two independent GPU
slots, with render-finished semaphores preallocated for each image. No
presentation feedback or display timing query is added to the draw loop.
Unsupported hardware, or a validation layer too old for these structures,
uses the established native WSI policy. Surface flags are rechecked whenever
the swapchain is recreated.

## Correctness

Windows x64, NVIDIA GeForce GTX 1650 SUPER, driver 610.88, 240 Hz display.
The preserved pre-change release facade executable (SHA-256
`2596DEEF085056593428835775FE5FED7E3B8B7DBCEC45579FEA0531FA5D3824`)
produced 627 RGBA captures. All 627 matched byte-for-byte with the two-slot
modern preview; all 627 also matched with the preview forced to its legacy
path by the installed SDK 1.4.309 Khronos synchronization validation layer.
The fixture covers layered sprites, depth-tested meshes, alpha and additive
blending, render targets, dynamic RGBA/YUV updates, asset replacement,
resize, suspension/resume, and switching present modes. Modern WSI itself was
not tested with a revision-3-aware validation layer on this computer.

The complete Windows x64 DeadSync debug build and application check passed.
An isolated portable launch of the actual executable loaded a synthetic test
song, initialized the modern swapchain (`preview_modern=true`, 3 images,
2 slots), compiled/reused the noteskin cache, reached `ScreenTitleMenu`,
and shut down without touching the normal game's configuration. Core renderer
name and config round-trip tests, theme choice order, both GPU slot tracker
tests, the four Vulkan architecture checks, and all 14 preview-crate tests
passed. The render facade and theme also passed an i686-pc-windows-msvc
compile check. `cargo tree -e all` for the preview crate lists only itself.

## Performance

Release facade fixture, visible 960x540 window, actual decoded video updates,
2,400 measured frames per case after 48 warmup frames. Standard Vulkan and
preview executed sequentially with the same workload; all 9,600 presents per
backend were accepted and the final image hash in each case was
`bbd57049db5f743e`. Times below are milliseconds, except last column (microseconds).

| Mode | Draw p50 standard ? preview | Draw p99 standard ? preview | Draw max standard ? preview | Present p99 standard ? preview (?s) |
| --- | ---: | ---: | ---: | ---: |
| Mailbox | 0.500 ? 0.354 | 0.865 ? 1.647 | 2.720 ? 2.517 | 627 ? 95 |
| Mailbox, backpressure | 0.505 ? 0.327 | 0.883 ? 1.215 | 5.425 ? 2.366 | 656 ? 85 |
| Immediate | 0.524 ? 0.305 | 1.143 ? 1.498 | 3.682 ? 2.357 | 859 ? 123 |
| FIFO (VSync) | 4.167 ? 4.165 | 4.750 ? 4.347 | 6.131 ? 4.990 | 934 ? 76 |

Median uncapped draw cost was 29?42% lower and present-call p99 was 85?92%
lower. The uncapped draw p99 was worse in this run, even though the measured
maximum improved: the faster present call changes where waiting occurs. This
is not a universal throughput or tail-latency win. In the first one-slot
experiment, Mailbox draw p99 reached 4.007 ms; allowing a second independent
GPU slot reduced it to 1.647 ms in the longer measurement. That is why the
integrated preview does not use the standalone sprite renderer's single-slot
default. The FIFO interval is limited by refresh; its improvement is in the
tail rather than unlimited FPS. These tests measure host execution/present
requests, not actual photons, and do not establish zero-stutter guarantees
across different drivers, GPUs, compositors, or long gameplay sessions.

## Reproduction

```powershell
cargo test --release --offline --locked -p deadlib-render --test vulkan_paced --no-run
$env:DEADLIB_WGPU_PACING_FRAMES = '2400'
$env:DEADLIB_WGPU_PACING_VIDEO = '1'
cargo test --release --offline --locked -p deadlib-render --test vulkan_paced preview_application_pacing -- --ignored --exact --nocapture
$env:DEADLIB_VULKAN_PREVIEW = '1'
cargo test --release --offline --locked -p deadlib-render --test vulkan_paced preview_application_pacing -- --ignored --exact --nocapture
```

For pixel comparisons, use `preview_application_pixels` with
`DEADLIB_NATIVE_SCENE_CAPTURE_DIR` set to separate existing output directories
for each backend. Add `DEADLIB_VULKAN_PREVIEW_VALIDATE=1` to validate the preview
route (older validation layers deliberately use legacy WSI). The native
composition capture test also accepts `DEADSYNC_NATIVE_GAMEPLAY_VULKAN_PREVIEW=1`
to select the preview for its existing gameplay fixtures.
