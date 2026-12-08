# Pass 8: native adapter and device negotiation

This pass removes the assumption that a physical device with graphics
queue family zero and the swapchain extension is automatically usable.
It follows the native Vulkan path of the shipped WGPU 31.0.1 reference
(`wgpu-core/src/instance.rs`, `wgpu-hal/src/vulkan/adapter.rs`, and
`wgpu-hal/src/vulkan/swapchain/native.rs`). No reference handles or new
dependency packages are used. The experimental Windows x64 preview
remains opt-in; the normal Vulkan (wgpu) choice is unchanged.

## Selection and capability checks

- High-performance preference is discrete, integrated, other, virtual,
  CPU, with stable enumeration-order ties. The preceding preview had
  `Other` and `VirtualGpu` reversed. A candidate that cannot outrank an
  already compatible device avoids expensive extension/surface/format
  queries. Rejection of a preferred but incompatible device does not
  hide a suitable lower-ranked one.
- Preserve the reference's graphics/present queue-family-zero rule.
  Query the actual surface capabilities, formats and present modes before
  opening a device. The adapter and swapchain share the same identity
  transform, image count, color space, format, alpha and mode contract.
  A transient drawable extent is not treated as an immutable adapter
  property. Swapchain creation still queries current capabilities, rather
  than using a stale startup snapshot.
- Check the native renderer's actual format features (RGBA8 and R8
  sampling/upload, blendable RGBA8 and floating-point actor-frame targets,
  D16/D32 depth, and the chosen surface format/blend/readback contract),
  available device-local and host-visible memory, power-of-two mapped
  memory/alignment constraints and the pipeline's vertex, push-constant
  and descriptor limits. Each required format is queried once, even if
  the surface format is also an offscreen format. Unsupported formats are
  diagnosed before constructing hundreds of pipelines or allocating assets.
- Require Vulkan 1.1 for the existing SPIR-V and memory requirements2
  path. Device driver properties are queried only when core 1.2 or its
  extension permits them. Nonconformant drivers are excluded as in the
  reference (MoltenVK exception). PCI topology is obtained in the same
  properties2 query when supported, and logged alongside the driver,
  vendor/device identifiers and chosen completion mode.
- Explicitly check required instance extensions before creation; expose
  optional `VK_EXT_swapchain_colorspace` when advertised, as the reference
  does. Request a validation messenger only if the required layer and
  extension are available, failing early when explicitly requested but
  unavailable (the previous preview failed later in initialization).

## Completion negotiation

Core timeline semaphores require effective Vulkan 1.2+ and the actual
timeline feature bit. A Vulkan 1.1 device may use the KHR extension
with that feature; otherwise use the existing fence-pool completion
implementation. The reference's current driver exclusions are applied:
VeriSilicon vendor ID, Imagination proprietary driver, and Arm proprietary
releases before r46/g24 (including unknown release strings). Do not
request a known-broken timeline feature even when its bit is advertised.
Forced fence tests use the same selection path. Extension names and
feature chains passed to device creation match the selected completion
mode, and driver/device properties are not queried in the frame loop.

The native graphics path does not enable WGPU's unrelated compute or
WebGPU validation features/limits. This is renderer-specific eligibility,
not an attempt to duplicate the entire WebGPU adapter contract or
guarantee selection on devices unsupported by one implementation. Failure
to open the selected logical device remains an error, not a hidden
switch to a different GPU. No DXGI/Vulkan interop swapchain is implemented
by this native preview; the actual reference uses its default native WSI.
Linux-specific hybrid-GPU workarounds, platform support and physical
multi-adapter hardware tests are still separate work.

## Reproducing the comparison

The new `preview_adapter_initialization` fixture times the real facade's
backend construction (native window already created) in a fresh process.
After timing it creates RGBA/YUV textures, submits the mixed scene and
checks a screenshot. Priming driver shader caches once per backend makes
the repetitions comparable; this does not reset the OS/driver pipeline
cache or measure a guaranteed cold-cache first-ever launch.

```powershell
cargo test --locked --release -p deadlib-render --features native-wgpu-vulkan-preview --test native_wgpu_preview --no-run
cargo test --locked --release -p deadlib-render-backend-wgpu --lib --no-run
python tools/wgpu-vulkan-reference/compare-adapter.py <facade-test.exe> --reference-probe <wgpu-test.exe> --runs 7
```

The optional `--previous <preserved-before-negotiation-test.exe>` also
measures the previous native preview using the same fixture. The reference
probe reads the original backend's real adapter info and checks matching
vendor/device IDs and PCI address where available, rather than assuming
that two adapters with the same display name refer to the same hardware.

## Measured results

Windows x64, Rust 1.100.0, NVIDIA GTX 1650 SUPER, driver 610.88.
The actual WGPU adapter and native preview both reported vendor/device
`10de:2187` and physical PCI address `0000:03:00.0`; both used queue
family zero and two actual native swapchain images. The native device
enabled core timeline semaphores, or the existing fence pool when
explicitly forced. First-frame pixel digest was `0ab5a569794fb103`
in every initialization run.

Seven alternating release runs per implementation, after the single
driver-cache priming launch:

| Backend | Median initialization ms | Minimum | Maximum |
|---|---:|---:|---:|
| WGPU reference | 591.428 | 566.674 | 610.961 |
| Native before | 427.182 | 408.401 | 465.971 |
| Native negotiated | 444.173 | 426.019 | 456.188 |

The new preview remains about 25% faster than WGPU at initialization.
Compared to the preceding native implementation, the extra cold checks
and measurement variation increase the final median by about 17 ms;
the observed ranges overlap. The earlier interleaved series before
adding PCI topology reported 588.714 / 437.745 / 440.703 ms respectively.
There is no extra device capability query, allocation or feature branch
in normal draw or presentation. The first priming launches of the final
binary were 1,135 ms native / 1,189 ms WGPU; these are not standardized
cold-driver-cache measurements.

The final release facade again passed all 627 byte-for-byte screenshot
comparisons. Both mixed AFT and streamed video workloads accounted for
16,384 timed submissions per backend, with unchanged screenshot digests
`6a2bf4874cc45977` and `bbd57049db5f743e`. Median of three per-run
percentiles and maximum across runs, milliseconds between frame starts:

| Workload/mode | WGPU p50 | Native p50 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---:|---:|---:|---:|---:|---:|
| AFT Mailbox | 0.678 | 0.416 | 0.960 | 0.682 | 2.275 | 1.793 |
| AFT Mailbox + pressure | 0.684 | 0.433 | 0.968 | 0.667 | 2.491 | 1.662 |
| AFT Immediate | 0.658 | 0.411 | 0.917 | 0.667 | 2.113 | 2.324 |
| AFT FIFO | 4.167 | 4.165 | 4.362 | 4.410 | 4.603 | 5.162 |
| Video Mailbox | 0.755 | 0.459 | 1.072 | 0.674 | 2.751 | 1.746 |
| Video Mailbox + pressure | 0.764 | 0.484 | 1.008 | 0.714 | 2.081 | 2.954 |
| Video Immediate | 0.742 | 0.461 | 1.007 | 0.656 | 2.241 | 1.849 |
| Video FIFO | 4.167 | 4.167 | 4.359 | 4.443 | 4.852 | 5.170 |

Uncapped medians and p99 remain significantly faster. FIFO remains
refresh-bound and the small p99 regression in the isolated fixture
still prevents a universal stutter-parity claim. The default backend
is deliberately not changed.

The native unit suite passes 26 tests, including stable ranking across
eligible subsets and rotations, completion feature/extension/driver
combinations, invalid capabilities, required format masks and the
shared surface contract. The lifecycle and 4,608-asset allocation
pressure tests passed in both native timeline and forced-fence modes
with synchronization validation enabled and no errors; the final PCI
metadata revision also reran both validated lifecycle cases. The
architecture guard and default/feature-enabled app build checks pass.
Preserved test binaries and measured logs are in
`C:/temp/deadsync/wgpu-adapter-ab`.

See [pass 9](native-linux.md) for the subsequent Linux X11/Wayland
preview and software Vulkan verification.
