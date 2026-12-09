# Consolidate Vulkan on the validated native paced backend

Baseline: `ded47c47d` (before the consolidation). The renderer formerly exposed
as "Vulkan (paced)" is now the sole Vulkan implementation and has the canonical
display/saved configuration name "Vulkan". The previous independent renderer,
its GLSL and 14 generated debug/release SPIR-V files, its profile-selection
build script, and its obsolete staging tests are removed. The shared vertex
attribute layouts are extracted unchanged into `vertex_input.rs`.

The paced queue, synchronization, allocation, texture ownership, swapchain
policy, render recording and eight WGSL-derived SPIR-V modules are retained.
The facade no longer has duplicate Vulkan backend/texture enum variants or
dispatch paths. The existing host-provided application and engine names are
passed to the Vulkan instance. The context already supported native Metal
surface creation and portability enumeration; the new implementation is
compiled on the same eligible 64-bit targets as the previous Vulkan choice.
Non-Windows completion reports do not synthesize a host presentation clock.

Old `Vulkan`, `Vulkan (paced)`, `Vulkan (wgpu)`, and their existing spelling
aliases all read as the same backend and save the canonical `Vulkan` label.
32-bit and Windows 7 targets keep their OpenGL fallback. The normal renderer
menu has exactly one Vulkan entry. Metal, OpenGL and Software are unchanged.

The separate shader developer tool now defaults to the retained pinned WGSL
compiler. The legacy shaderc build path and its dependency closure have been
removed; CI regenerates/verifies the eight retained SPIR-V modules. The
production workspace still has no WGPU or shader compiler dependency.
Vulkan entry points use the already-established runtime loader; the unused
linked-loader feature and old profile build script are no longer needed.

## Validation

On Windows x86-64 MSVC, GTX 1650 SUPER (driver 610.88), the release
`vulkan_paced` integration test executable was saved before the change and
rebuilt after it. The hidden adapter initialization/texture/scene capture
test selects the same NVIDIA adapter, timeline-core completion, MAILBOX
present policy, BGRA8 format and two swapchain images. The previous
Vulkan (paced) and new canonical Vulkan capture hash is identical:
`0ab5a569794fb103`. The release test executable shrank from 2,345,472 to
2,267,136 bytes (78,336 bytes, 3.34%). This is not a measurement of the
full game's executable or FPS. The GPU work and pacing algorithms are
unchanged, so no FPS improvement is claimed.

- All 54 ordinary renderer/core tests and 278 configuration/theme tests passed.
- GPU allocator pressure/reuse passed under synchronization validation on both
  timeline-core and fence-pool completion. 4,608 resident assets used 4,629
  live allocations and four native memory blocks in both modes.
- The hidden model-depth/isolation and resize pixel test passed for Vulkan
  and OpenGL. Linux WSL2 X11, Mesa llvmpipe 25.0.7, also completed the
  canonical Vulkan initialization/texture/draw/capture smoke test through
  the real MAILBOX swapchain.
- Five targeted architecture tests passed, including the single Vulkan
  backend/choice guard and host instance-name contract.
- The shader tool's locked check and `spirv-val --target-env vulkan1.1`
  passed for all eight retained modules.
- The full Windows application and shell test compilation checks, Windows i686 renderer check, and macOS
  aarch64 renderer type check passed. No macOS GPU/runtime measurement was
  available on this host.

Artifacts: `target/vulkan-unify-ab` contains baseline/candidate test
executables, capture hash logs, render and configuration test logs, shader
verification logs, and cross-target check results.
