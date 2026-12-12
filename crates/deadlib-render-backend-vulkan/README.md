# DeadSync Vulkan scene renderer

The game uses this renderer for sprites, meshes, video, offscreen passes and
presentation. It requires a Vulkan 1.1 driver and the system Vulkan loader.
The crate depends directly on local DeadSync libraries only. Platform and
window libraries can still have their own external dependencies.

In v0.6.1641, **Vulkan (Preview)** used this scene renderer with modern
presentation enabled. The single **Vulkan** option now probes for that path
automatically. Drivers that lack the required extensions or surface support
use standard swapchain presentation. Older validation layers also use this
fallback.

The [WSI helper](wsi/) supplies the Vulkan loader and presentation logic.
Its standalone sprite benchmark is excluded from game builds. The scene
renderer uses the same drawing code on both presentation paths. It resolves
the enabled instance and device functions once and selects core timeline
semaphores, the KHR extension or fences according to device capabilities.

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
Older validation layers exercise standard swapchain presentation.
