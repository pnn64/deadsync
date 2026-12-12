# DeadSync Vulkan scene renderer

The game uses this renderer for sprites, meshes, video, offscreen passes and
presentation. It requires a Vulkan 1.1 driver and the system Vulkan loader.
The crate depends directly on local DeadSync libraries only. Platform and
window libraries can still have their own external dependencies.

The [standalone renderer crate](../deadlib-render-backend-vulkan-preview/)
provides the shared loader and modern presentation negotiation. The game
keeps one renderer for all drivers. It resolves the enabled instance and
device functions once, and selects core timeline semaphores, the KHR
extension or fences according to device capabilities.

## Updating the Vulkan bindings

Normal builds use the checked-in Rust declarations and SPIR-V. The
developer generator reads Khronos `vk.xml` to produce the records in
`src/vk/generated.rs` and command wrappers in `src/api/calls.rs`.
The [Vulkan-Headers license](../deadlib-render-backend-vulkan-preview/LICENSE-Vulkan-Headers)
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
py -B crates/deadlib-render-backend-vulkan-preview/tools/verify_abi.py "$env:VULKAN_SDK/Include" --scene-xml $xml
```

On Linux the layout verifier uses `cc` and the Xlib, XCB and Wayland headers.
It compares C and Rust sizes, alignments and individual field offsets.

## Testing

```sh
cargo test --locked -p deadlib-render-backend-vulkan -p deadlib-render-backend-vulkan-preview --lib
cargo run --locked -p deadlib-render-backend-vulkan --example surface_probe
cargo test --locked -p deadlib-render --test vulkan_paced -- --ignored --exact preview_application_pixels --nocapture
```

The last two commands require a Vulkan-capable desktop. Set
`DEADLIB_NATIVE_SCENE_CAPTURE_DIR` to an existing directory to save the
627 application captures for byte comparison. Set `DEADLIB_VULKAN_VALIDATE=1`
with the Khronos validation layers installed to check synchronization.
Older validation layers exercise standard swapchain presentation.
