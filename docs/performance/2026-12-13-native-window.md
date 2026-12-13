# Native desktop window measurements, 2026-12-13

The reference is the window crate at `2e097e8fc` with winit 0.30.13. The replacement calls Xlib, XCB, RandR, Wayland, xkbcommon and AppKit through the system interfaces. The existing `raw-window-handle` renderer API is unchanged. Windows continues to use its existing Win32 implementation.

| Normal external packages reachable from deadsync | Before | After |
| --- | ---: | ---: |
| Linux x86-64 | 108 | 63 |
| FreeBSD x86-64 | 108 | 64 |
| macOS arm64 | 75 | 53 |
| Windows x86-64 | 52 | 52 |

These counts compare the graph after the separate D-Bus changes with the graph after removing winit. Each name and version is counted once. No new Cargo packages appeared on these targets.

## Linux measurements

Debian under WSL2, Xeon E5-2696 v4, Rust 1.100.1, release with LTO and opt-level 3, CPU 6. Xvfb used a 1280 by 720 screen. Weston used its headless backend, Pixman and desktop shell. The comparison uses the calling thread's hardware cycles excluding kernel and hypervisor time. Each row gives median cycles per operation over 32 alternating pairs after warmup. The polling test runs each loop separately for 32 batches of 512 requested redraws after warmup.

| Operation | X11 reference | X11 native | Wayland reference | Wayland native |
| --- | ---: | ---: | ---: | ---: |
| Inner size | 11,903.20 | 10,790.25 | 67.59 | 3.42 |
| Scale factor | 45.18 | 2.32 | 45.28 | 2.31 |
| Outer position | 11,836.14 | 10,615.14 | 11.27 | 4.20 |
| Minimized | 11,714.97 | 10,354.15 | 6.31 | 2.20 |
| Focus | 49.19 | 2.58 | 49.28 | 2.57 |
| Current monitor | 188.24 | 94.31 | 83.74 | 7.18 |
| Fullscreen query | 62.29 | 53.27 | 66.28 | 53.23 |
| Redraw request | 165.66 | 7.91 | 26.10 | 7.92 |
| Display and window handle pair | 7.63 | 7.24 | 86.55 | 7.27 |
| Worker queue send | 148.90 | 58.42 | 143.23 | 58.30 |
| Poll and deliver one redraw | 4,939.03 | 1,558.68 | 2,194.80 | 457.50 |

The X11 inner size, outer position and minimized getters query the server on each call in both implementations. Using Xlib for these three requests cost 39-46% more cycles than the reference. Direct calls into system XCB on Xlib's connection preserved synchronous results and reduced median cycles by 9-12%. Xvfb round-trip wall times were close, with median changes of +0.4%, -0.1% and -1.5% respectively in this run. A second 32-pair X11 run measured -0.8%, -0.2% and -0.2%. All three used fewer cycles in both runs. The Wayland monitor measurement uses an unpresented window without an assigned output. The redraw microbenchmark coalesces repeated requests. The poll test measures delivery, with no rendering. Proxy sends measure queueing a burst of u32 values before draining, excluding time asleep.

## Allocation traffic

A separate instrumented build counted successful Rust allocations on the measured thread for 1,000 calls after three warmups. Each cell gives allocation count and requested bytes. Native C allocations, library internals, shared memory for decorations and compositor memory are outside the Rust allocator. None of the measured paths used realloc or grew an existing allocation on either side.

| Operation | X11 reference | X11 native | Wayland reference | Wayland native |
| --- | ---: | ---: | ---: | ---: |
| Inner size | 2,000 / 56,000 | 0 / 0 | 0 / 0 | 0 / 0 |
| Outer position | 2,000 / 64,000 | 0 / 0 | 0 / 0 | 0 / 0 |
| Minimized | 2,000 / 72,000 | 0 / 0 | 0 / 0 | 0 / 0 |
| Current monitor | 2,000 / 150,000 | 0 / 0 | 0 / 0 | 0 / 0 |
| Redraw request | 32 / 16,128 | 0 / 0 | 0 / 0 | 0 / 0 |
| Worker queue | 32 / 16,128 | 6 / 3,192 | 32 / 16,128 | 6 / 3,192 |
| Scale, focus, fullscreen query and borrowed handles | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |

Worker queue live and peak increases were both 16,128 bytes before and 3,192 bytes after. These are additional blocks retained by pending events. The new queue keeps one empty batch per side for reuse after draining.

### Including native library calls

The isolated glibc probe counts calls on the benchmark thread to malloc, calloc, realloc, aligned_alloc and posix_memalign. It includes Rust allocations. The three synchronous X11 queries each incurred 3,000 additional calls and 80,000 additional bytes per 1,000 operations on **both** sides. All other measured rows were unchanged. The probe saw no reallocations or growth. It excludes direct memory mappings, private library allocators and other threads.

| X11 operation, 1,000 calls | Reference allocations | Native allocations | Reference bytes | Native bytes |
| --- | ---: | ---: | ---: | ---: |
| Inner size | 5,000 | 3,000 | 136,000 | 80,000 |
| Outer position | 5,000 | 3,000 | 144,000 | 80,000 |
| Minimized | 5,000 | 3,000 | 152,000 | 80,000 |

## Checks and limits

* Both backends passed create, enumerate, borrow, resize, redraw, delayed worker wake, FIFO delivery of 1,024 events and closed-proxy checks. The old evdev comparison covered all 65,536 u16 values. An isolated Xvfb session matched 22 key events including press, release, Shift, Ctrl and text.
* The `deadlib-render` Vulkan application regression produced identical dimensions and hashes for all 627 captures on each backend against a separate build of the reference. This includes swapchain recreation and resize. Client-side Wayland controls are drawn in separate subsurfaces and differ visually from the old Adwaita frame. The hashes cover rendered application pixels only. The OpenGL and Vulkan projection test passed on both window systems through three resizes.
* These are headless Linux measurements. Physical display switching, multi-monitor hotplug, keyboard layouts beyond the test, desktop window managers, interactive Wayland controls and full gameplay frame pacing still need native validation. The AppKit and FreeBSD targets received Rust cross checks only. Their native compilation, behavior and performance remain unverified.

## Reproduction

The isolated reference harness needs the original dependency cache and Git history. On Linux x86-64, run the following from the repository with either an X11-only DISPLAY or a Wayland compositor and access to perf hardware counters. The keyboard test creates its own Xvfb display and uses the system XTest library.

```sh
python3 tools/window-reference/run.py --scancodes
python3 tools/window-reference/run.py --check
python3 tools/window-reference/keyboard.py
taskset -c 6 python3 tools/window-reference/run.py --pairs 32
taskset -c 6 python3 tools/window-reference/run.py --dispatch
taskset -c 6 python3 tools/window-reference/run.py --allocations
taskset -c 6 python3 tools/window-reference/run.py --system-allocations
cargo test --locked -p deadlib-window
cargo test --locked -p deadlib-render --test projection gpu_resize_preserves_caller_projection -- --ignored
cargo test --locked -p deadlib-render --test vulkan_paced preview_application_pixels -- --ignored --nocapture
```

For pixel comparison, run the last command in both trees on the same display backend and compare the `app-pixels` records in order.
