# DeadSync Vulkan scene renderer

The game uses this renderer for sprites, meshes, video, offscreen passes and
presentation. It requires a Vulkan 1.1 driver and the system Vulkan loader.
The renderer uses only local DeadSync libraries and loads Vulkan directly
through the [dependency-free system loader](wsi/).

**Vulkan** follows the original v0.6.1641 swapchain policy, including when
loading a saved **Vulkan (Preview)** setting. It requests the minimum image
count the surface supports. Each image the driver actually returns adds a
rotating acquisition slot and a command pool. Acquisition order can differ
from slot order, so render-finished semaphores are allocated on demand and
reused only after reacquiring the corresponding image.

The renderer resolves instance and device functions once and selects core
timeline semaphores, the KHR extension or fences according to device
capabilities. The standalone benchmark is the only renderer that experiments
with present ID 2 and present timing. To check a game run, set
`LogLevel=Info` and look for `Vulkan: using standard swapchain presentation`
in `deadsync.log`. The line includes the resolved mode, requested and
actual image counts, and number of slots.

See the [Windows frame timing comparison](../../docs/performance/2026-12-18-vulkan-standard-swapchain.md)
for measurements against both tagged builds.

## Multisampling

`MsaaSamples=4` in `deadsync.ini` multisamples the main pass and resolves it
into the swapchain image. Accepted values are 1 (off, the default), 2, 4 and
8, reduced to what the device supports, and read at startup. Four samples use
Vulkan's standard locations, a rotated grid, on devices that report
`standardSampleLocations`. Shader varyings use centroid interpolation so that
edge samples cannot read past an atlas frame. Offscreen actor-frame targets
remain single-sampled. With `LogLevel=Info` the log reports the count in use.

## Updating the Vulkan bindings

Normal builds use the checked-in Rust declarations and SPIR-V. The
developer generator reads Khronos `vk.xml` to produce the records in
`src/vk/generated.rs` and command wrappers in `src/api/calls.rs`.
The [Vulkan-Headers license](wsi/LICENSE-Vulkan-Headers)
covers the registry declarations.

When using a new Vulkan command, add it to the appropriate dispatch table
in `tools/generate_scene.py`. Add structures reachable only through
`pNext` to `EXTRA` and define the permitted chain in `src/vk.rs`.
The generator scans the game renderer sources for referenced enumerants
and setters. Check the generated diff after changing those uses. Commands
with special result handling belong in `MANUAL` and `src/api.rs`.

From the repository root, use Python 3.10+ and the Vulkan SDK. These
commands use the registry from SDK 1.4.309.0. Run the layout check in a
64-bit Visual Studio developer shell on Windows.

```powershell
$xml = "$env:VULKAN_SDK/share/vulkan/registry/vk.xml"
py -B crates/deadlib-render-backend-vulkan/tools/generate_scene.py $xml
py -B crates/deadlib-render-backend-vulkan/wsi/tools/verify_abi.py "$env:VULKAN_SDK/Include" --scene-xml $xml
```

On Linux the layout verifier uses `cc` and the Xlib, XCB and Wayland headers.
It compares C and Rust sizes, alignments and individual field offsets.

## Testing

```sh
cargo test --locked -p deadlib-render-backend-vulkan -p deadlib-vulkan-wsi --lib
cargo run --locked -p deadlib-render-backend-vulkan --example surface_probe
cargo test --locked -p deadlib-render --test vulkan_paced -- --ignored --exact preview_application_pixels --nocapture
```

The last two commands require a Vulkan-capable desktop. Set
`DEADLIB_NATIVE_SCENE_CAPTURE_DIR` to an existing directory to save the
627 application captures for byte comparison. Set `DEADLIB_VULKAN_VALIDATE=1`
with the Khronos validation layers installed to check synchronization.
