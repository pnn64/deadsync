# Pass 9: Linux native Vulkan preview (X11 and Wayland)

The independently owned Vulkan WGPU-style renderer now builds and runs
on 64-bit Linux as well as Windows. It uses the existing native Vulkan
window-handle translation (`native_surface.rs`) for Xlib, XCB and
Wayland; no new application dependency or window-system library is
introduced. The Linux window implementation remains the existing
deadlib-window wrapper. macOS and 32-bit targets are not enabled by
this pass.

In the full build this is still explicitly selected at both build time and runtime
(see [pass 10](native-only.md) for the separate WGPU-free build):

```sh
DEADSYNC_NATIVE_VULKAN_PREVIEW=1 cargo run --release --features native-wgpu-vulkan-preview --bin deadsync
```

Select the existing **Vulkan (wgpu)** configuration. With no environment
opt-in (even in a feature-enabled build), the original WGPU renderer
is still selected. The old native Vulkan renderer is unaffected.

## Platform contract

- Preserve actual Linux swapchain limits and image counts. The acquire
  ring is sized from the returned swapchain images, not a Windows count
  or a fixed three-slot ring. The reference's FIFO acquisition fence is
  Windows-only; Linux waits for the appropriate previous queue submission
  without adding a FIFO acquisition fence.
- Both reference and native Linux backends publish completed nonzero
  present IDs but have **no** calibrated host present timestamp or
  refresh estimate. The WGPU application currently returns zero for
  host completion timestamps outside Windows. Keep the exact contract
  (`Unknown` clock, zero host/interval/refresh), rather than inventing
  a monotonic timestamp and treating GPU completion as scanout.
- Apply the reference's Linux Optimus presentation restriction only
  when the NVIDIA Optimus layer is present and there is an exposed
  discrete NVIDIA adapter: Intel integrated Mesa releases below 21.2
  are not eligible to present in this configuration. Missing/malformed
  Mesa versions follow the reference's parsing behavior. This is cold
  negotiation only and adds no per-frame work.
- Enable explicit any-thread event-loop construction on Linux for the
  existing auxiliary graphics tests. This uses winit's existing common
  Linux setting, without forcing an X11/Wayland backend or changing the
  main game event loop.
- The read-only WGPU HAL reference probe and its existing ash dev edge
  are now also available on Linux for comparing the actual image counts
  and queue family. No reference Vulkan handles enter the native renderer.

## Testing on a Linux device

```sh
cargo test --locked --profile local -p deadlib-render --features native-wgpu-vulkan-preview --test native_wgpu_preview --no-run
cargo test --locked --profile local -p deadlib-render-backend-vulkan -p deadlib-render-backend-wgpu --lib --no-run
```

On an existing X11 display, unset `WAYLAND_DISPLAY` and `WAYLAND_SOCKET`
before running the comparison; on an existing Wayland display, unset
`DISPLAY`. Keep the corresponding display and runtime directory valid.

```sh
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET python3 tools/wgpu-vulkan-reference/compare-adapter.py <facade-test> --reference-probe <wgpu-unit-test> --runs 5
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET python3 tools/wgpu-vulkan-reference/compare-app.py <facade-test> --frames 256 512 1024
env -u DISPLAY python3 tools/wgpu-vulkan-reference/compare-app.py <facade-test> --frames 256 512 1024
```

Khronos validation must be available for the pixel and lifecycle tests.
Run `native_application_texture_lifecycle` and
`native_allocator_pressure_and_reuse` from the native unit-test
executable with `--ignored --nocapture --test-threads=1`, then repeat
with `DEADLIB_NATIVE_WSI_FORCE_FENCES=1`. These test actual surface
recreation, suspended writes, resource retirement and allocation reuse.

## Measured Linux results

This host exposes only **llvmpipe software Vulkan** in WSL2, not a
native discrete Linux GPU. The measured environment is Debian x86-64,
Rust 1.100.1, Mesa 25.0.7 / LLVM 19.1.7, local profile (release
optimization + ThinLTO). Independent Xvfb X11 and Weston 14.0.2
headless Wayland displays ran off the user's desktop. Weston used
Pixman and a 240,000 mHz headless output; the application timing window
was 960x540. Both implementations used the same software ICD, six
fixed CPU cores and four llvmpipe worker threads. Other host activity
was present; no compiles or other own benchmarks ran during the
interleaved measurements. These are useful Linux WSI and CPU-driver
regressions, **not physical scanout, dedicated GPU, or universal
stutter measurements**.

For each display, all 627 indexed raw screenshots matched byte for
byte (1,254 comparisons across the two window systems), including
the actual odd-dimension 101x79 resize, pending upload/replacement,
offscreen targets, video and fallback projection. Linux completion
IDs and zero host-clock fields were asserted on each readback.
The initial adapter smoke-test capture digest is `c77d70e8a6640d24`;
it is identical between the two renderers on both Linux displays.

Median backend initialization (five alternating fresh-process runs
after a driver-cache priming launch, milliseconds):

| Display | WGPU | Native |
|---|---:|---:|
| X11 | 863.403 | 671.853 |
| Wayland | 943.540 | 719.348 |

The two timed workloads each accounted for 7,168 frames/backend per
display (256, 512 and 1,024 measured frames per present case after
warmup). Total: 28,672 measured frames/backend across both displays.
All attempts submitted successfully; AFT digest `7aa0b30b3dff53b1`
and streamed-video digest `41d239b525a713b7` match the reference on
each display. Milliseconds between frame starts, medians of each
run's percentiles and the largest observed interval:

### X11

| Workload/mode | WGPU p50 | Native p50 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---:|---:|---:|---:|---:|---:|
| AFT Mailbox | 5.972 | 5.552 | 7.093 | 7.246 | 11.530 | 11.674 |
| AFT Mailbox + pressure | 6.152 | 5.027 | 6.693 | 6.107 | 7.359 | 8.772 |
| AFT Immediate | 5.517 | 5.026 | 6.487 | 6.108 | 8.292 | 8.388 |
| AFT FIFO | 5.559 | 4.985 | 6.708 | 7.399 | 8.808 | 9.243 |
| Video Mailbox | 5.967 | 5.855 | 7.045 | 7.223 | 7.645 | 9.986 |
| Video Mailbox + pressure | 6.562 | 5.318 | 7.127 | 6.858 | 7.973 | 7.344 |
| Video Immediate | 5.813 | 5.226 | 6.789 | 6.513 | 8.473 | 7.641 |
| Video FIFO | 5.878 | 5.270 | 6.974 | 6.611 | 9.661 | 8.561 |

### Wayland

| Workload/mode | WGPU p50 | Native p50 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---:|---:|---:|---:|---:|---:|
| AFT Mailbox | 6.037 | 5.565 | 6.739 | 6.277 | 9.496 | 7.512 |
| AFT Mailbox + pressure | 5.550 | 5.183 | 6.224 | 5.848 | 7.369 | 7.004 |
| AFT Immediate | 5.613 | 5.213 | 6.212 | 6.319 | 8.146 | 9.817 |
| AFT FIFO | 5.872 | 5.863 | 6.787 | 6.857 | 8.304 | 7.979 |
| Video Mailbox | 6.110 | 5.779 | 6.849 | 6.629 | 9.806 | 8.070 |
| Video Mailbox + pressure | 5.805 | 5.296 | 6.488 | 5.816 | 9.563 | 7.351 |
| Video Immediate | 5.748 | 5.331 | 6.279 | 5.715 | 6.953 | 5.966 |
| Video FIFO | 5.841 | 5.826 | 6.361 | 6.008 | 8.326 | 6.605 |

Startup improves by 22–24%, and all measured median frame intervals
are equal or lower, up to 19% lower. Several p99 or maximum intervals
are higher, particularly in the CPU-limited X11 cases. Do not promote
the Linux preview based on this single software adapter. Dedicated
Linux GPU/drivers, actual full-game long sessions, different compositors
and real deadline/scanout behavior remain necessary acceptance work.

## Native WSI and validation checks

The read-only Linux WGPU HAL probe and native facade selected llvmpipe
(`10005:0000`, no PCI address) on queue family zero. Both chose the
same actual image counts on each display, not merely the same requested
count. The FIFO acquisition fence is absent in all Linux modes:

| Display/mode | Surface min/max | Requested | WGPU actual | Native actual |
|---|---:|---:|---:|---:|
| X11 Mailbox | 3 / unlimited | 3 | 4 | 4 |
| X11 Immediate | 3 / unlimited | 3 | 3 | 3 |
| X11 FIFO | 3 / unlimited | 3 | 3 | 3 |
| Wayland Mailbox | 4 / unlimited | 4 | 4 | 4 |
| Wayland Immediate | 4 / unlimited | 4 | 4 | 4 |
| Wayland FIFO | 4 / unlimited | 4 | 4 | 4 |

All 28 native non-ignored unit tests and 19 reference unit tests pass.
On both X11 and Wayland, the actual native application texture
lifecycle/surface recovery and 4,608-asset allocator pressure cases pass
with synchronization validation enabled, once with core timeline
completion and once with the forced fence pool (eight live tests, zero
reported Vulkan errors). The uniform-memory software driver used three
VkDeviceMemory blocks to host over 4,630 live allocation tokens and
reused these blocks across alternating asset replacement. The Optimus
driver-selection workaround has synthetic boundary tests, not physical
hybrid GPU hardware evidence.

The full application passes `cargo check --locked --profile local
--bin deadsync` on Linux, both with and without
`native-wgpu-vulkan-preview`. Both application configurations and
backend test compilation also pass on Windows, as does the native
architecture guard.

The exact source snapshot, optimized executables, full logs and raw
captures are in the isolated WSL directory
`~/builds/deadsync-wgpu-linux-preview-20261208`; the local setup/runner
scripts and copies of the summary/validation logs are in
`C:/temp/deadsync/wgpu-linux-ab`. Test-only validation
and Weston packages were extracted locally, not installed into the
operating system. A private mount namespace provided scratch `/tmp`
for Xvfb without clearing shared WSL storage or changing the user's
desktop session.
