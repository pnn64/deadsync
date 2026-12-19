# Restoring the original Vulkan swapchain

The game now uses the standard presentation policy from v0.6.1641 with the
native Vulkan bindings. It requests the minimum supported image count and
rotates through one submission slot per image the driver returns. The
standalone timing experiment stays outside the game.

## Windows comparison

On a GeForce GTX 1650 SUPER with driver 610.88, original v0.6.1641 and the
restored renderer both requested and received two images. v0.6.1698 enabled
modern presentation and used three images. All three used two slots.
The [previous comparison](2026-12-09-vulkan-preview-integration.md) describes
the Preview path in v0.6.1641.

The table gives median and 99th-percentile draw time in milliseconds.
Each value is the median of three runs of the release render facade test.
The game uses the **Mailbox with backpressure** row when VSync is off and
Mailbox is selected.

| Mode | v0.6.1641 original p50 / p99 | v0.6.1698 p50 / p99 | Restored p50 / p99 |
| --- | ---: | ---: | ---: |
| Mailbox with backpressure | 0.515 / 0.794 | 0.345 / 1.435 | 0.498 / 0.763 |
| Mailbox without backpressure | 0.485 / 0.808 | 0.300 / 1.873 | 0.511 / 0.895 |
| Immediate | 0.506 / 0.853 | 0.328 / 1.889 | 0.510 / 0.808 |
| FIFO (VSync) | 4.167 / 4.524 | 4.165 / 4.415 | 4.168 / 4.514 |

With Mailbox backpressure, the restored renderer spent more time in the
typical draw than v0.6.1698 but less time on the slowest draws. The three
restored p99 measurements were 1.287, 0.739 and 0.763 ms. The p99 wait for
GPU completion fell from 1,114 to 48 microseconds, while the p99 present
call rose from 92 to 542 microseconds. The individual percentiles can come
from different frames.

This fixture measures host time on one GPU. It cannot establish when a
frame reached the display, whether players perceive a change in sync or
how fast the songwheel runs.

## Reproduction

Build the render test separately at each tag and on the current branch.
Leave `DEADLIB_VULKAN_PREVIEW` unset for the original v0.6.1641 path.
Run with validation disabled for timing. Rotate which build runs first
each round. The test uses a visible 960×540 window, video texture updates,
48 warmup frames and 1,200 measured frames per mode.

```powershell
$env:DEADLIB_WGPU_PACING_FRAMES = '1200'
$env:DEADLIB_WGPU_PACING_VIDEO = '1'
cargo test --release --locked -p deadlib-render --test vulkan_paced -- --ignored --exact preview_application_pacing --nocapture
```

All 43,200 measured frames submitted successfully. Each mode ended with
the same image hash (`bbd57049db5f743e`). In the separate
`preview_application_pixels` test, all 627 RGBA captures matched the
original byte for byte, including a second run of the restored renderer
with synchronization validation enabled. The capture test also matched
on v0.6.1698, so pixel equality alone would miss this change in pacing.
