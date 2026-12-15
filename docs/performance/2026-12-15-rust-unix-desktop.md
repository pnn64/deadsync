# Unix window and software surface port

The reference is the production C code from `e326e1e13`. The two Linux and
FreeBSD crates now use Rust for window management, keyboard compose, Wayland
decorations, storage and presentation. They still use the host display and
keyboard libraries through their native ABIs. The AppKit bridge retains
`native.h`. No desktop C headers are needed to compile these two crates on
Linux or FreeBSD.

## Method

Debian 13 on WSL2, x86-64, Xeon E5-2696 v4, Rust 1.100.1, release with
LTO. The client ran on CPU 6 and the private display server on CPU 2.
Xvfb used a 1280×720 depth-24 screen with MIT-SHM enabled or disabled.
Weston 14 used the headless Pixman backend at 1280×720 and 240 Hz.
The paired probes link both implementations into one executable.
Each framebuffer uses the same Rust window backend to isolate presentation.
The window probe compares the original and new window backends independently.

Cycles are per-thread user-space hardware cycles from `perf_event_open`.
They exclude kernel work, compositor work and time blocked in the kernel.
Each pair alternates which implementation runs first. The delta is the
median of the paired percentage changes. Absolute columns are independently
computed medians per operation, so their ratio can differ from the paired
result. Wall time was recorded separately. These are headless tests and
cannot establish frame pacing on a physical display.

## Software surfaces

There were 96 pairs per row, 48 per window order. Create includes a draw
and teardown. Grow includes four presents and teardown. Fill writes every
pixel before presenting. The other steady-state presents touch one pixel.

| Display | Operation | C cycles | Rust cycles | Paired change |
| --- | --- | ---: | ---: | ---: |
| X11 SHM | Create | 137,047 | 132,876 | −2.6% |
| | Grow | 120,884 | 116,798 | −3.5% |
| | Present 320×240 | 13,673 | 13,171 | −3.0% |
| | Present 854×480 | 13,170 | 12,834 | −3.5% |
| | Fill 854×480 | 369,068 | 366,500 | −0.4% |
| | Resize | 15,010 | 14,109 | −4.6% |
| X11 wire | Create | 141,244 | 138,100 | −1.9% |
| | Grow | 420,533 | 411,750 | 0.0% |
| | Present 320×240 | 6,998 | 6,578 | −5.1% |
| | Present 854×480 | 16,972 | 16,369 | −4.2% |
| | Fill 854×480 | 289,278 | 281,869 | −1.4% |
| | Resize | 20,695 | 19,244 | −5.0% |
| Wayland | Create | 182,875 | 180,302 | −1.6% |
| | Grow | 187,077 | 186,457 | −0.5% |
| | Present 320×240 | 29,149 | 28,267 | −3.1% |
| | Present 854×480 | 27,826 | 26,694 | −4.3% |
| | Fill 854×480 | 440,703 | 443,561 | −4.5% |
| | Resize | 34,871 | 34,439 | −1.6% |

The wire growth case was effectively flat. Wayland fill was variable.
Its separate medians rose 0.6% even though the median within-pair delta
favored Rust. Across these cases changes in median elapsed time ranged
from −1.0% to +1.6%.

XCB now uses the geometry reply to fence the preceding checked requests.
The client opens a probe file only if MIT-SHM is advertised. The Wayland
present path uses fixed argument arrays for attach, damage and commit.
Release state stays with each buffer proxy so the Rust surface can move.

## Allocations and growth

Counters run in separate binaries. One records Rust allocator calls and
requested growth. The other interposes glibc calls on the measuring thread,
including native library allocations, and records growth in usable bytes.
Neither counts shared mappings or display server allocations.

| Surface setup with first frame | C heap calls | Rust heap calls | Fewer requested bytes |
| --- | ---: | ---: | ---: |
| X11 SHM | 17 | 13 | 120 |
| X11 wire | 11 | 7 | 120 |
| Wayland | 65 | 64 | 88 |

All steady-state presentation, fill and alternating resize cases recorded
zero Rust allocations and zero growth after warmup. Native libraries still
allocate. Their per-frame counts were unchanged. Wire growth on both sides
used one Rust allocation and two reallocations per sequence, adding
1,332,480 bytes to reach 1,639,680 bytes. The two shared memory paths had
zero Rust heap growth. Wayland's original first-frame and growth batches
also recorded one glibc reallocation each, absent on the Rust side.

## Window loop

Window queries used 32 alternating pairs. The dispatch test ran 32
successive batches of 512 redraws per implementation after warmup.

| Operation | X11 C → Rust cycles | Wayland C → Rust cycles |
| --- | ---: | ---: |
| Poll and redraw | 1,619 → 967 | 455 → 438 |
| Size | 11,156 → 10,879 | 3.27 → 3.28 |
| Position | 11,031 → 10,785 | 4.18 → 4.20 |
| Minimized | 11,049 → 11,003 | 2.20 → 2.20 |
| Current monitor | 94.17 → 87.14 | 7.06 → 7.07 |
| Fullscreen | 53.36 → 53.29 | 53.24 → 53.21 |
| Scale | 2.31 → 2.32 | 2.32 → 2.32 |
| Focus | 2.57 → 2.57 | 2.57 → 2.57 |
| Redraw request | 8.07 → 8.07 | 8.07 → 8.07 |
| Handles | 7.25 → 7.24 | 7.26 → 7.25 |
| Proxy send | 58.06 → 58.01 | 58.42 → 58.43 |

X11 consumes the event count already returned by XPending. A single
monitor is necessarily the match or the fallback. Cached query differences
were below 0.1 cycles. An early Wayland fullscreen outlier of +25% did
not recur in three 24-pair repeats or the final 32-pair measurement.

Both window backends had zero Rust allocations for the measured queries
and redraw requests. Each live XCB size, position or minimized query still
used three system allocations totaling 80 bytes. A batch of 1,000 proxy
sends used six allocations totaling 3,192 bytes on each side, with no
reallocations. Window setup is outside the window counters.

## Behavior and limits

- Both window backends matched monitor information, resize, redraw,
  cross-thread wake, 1,024 FIFO events and shutdown. XTest matched 22
  focused keyboard events including modifiers and releases on Xvfb.
- Both X11 transports passed 32 frames with readback over three sizes.
  Weston screenshots matched all 215,553 RGB pixels per implementation
  across 320×240, 513×257 and 96×72.
- The title bar regression checks ARGB pixels against the old header at
  ten widths in fixed and resizable windows with and without the game title.
- The OpenGL and Vulkan projection resize tests passed. All 627 Vulkan
  application captures per backend had matching dimensions and hashes
  against a separate release build of the reference using Mesa lavapipe.
- These results cover headless Linux. Physical monitor switching, hotplug,
  mixed DPI, interactive decorations, and full gameplay frame pacing
  remain unmeasured. FreeBSD, Linux arm64, Windows and macOS received
  Rust compile checks only. The macOS check omitted the Apple SDK.

## Reproduction

The paired probes require the pinned Git object, an offline Cargo cache,
the C toolchain and desktop headers for the reference, glibc for heap
instrumentation and access to hardware cycle counters. Run the measurement
block on each private display with the same CPU affinity on both sides.
For the wire fallback, disable MIT-SHM on Xvfb. For X11, unset both
WAYLAND_DISPLAY and WAYLAND_SOCKET.

```sh
for kind in window framebuffer; do
    for mode in cycles allocations heap; do
        python3 tools/window-reference/paired.py "$kind" "$mode"
    done
done
b=target/unix-reference
for side in old new; do "$b/window-cycles" 1 "$side"; done
taskset -c 6 "$b/window-cycles" 32 bench
taskset -c 6 "$b/window-cycles" 1 dispatch
for order in normal reverse; do
    taskset -c 6 "$b/framebuffer-cycles" 48 "$order"
done
for mode in allocations heap; do
    taskset -c 6 "$b/window-$mode" 1 bench
    taskset -c 6 "$b/framebuffer-$mode" 1 normal
done
cargo test --release --locked -p deadlib-window -p deadlib-render-backend-software
cargo run --release --locked -p deadlib-render-backend-software --example framebuffer_probe
cargo test --release --locked -p deadlib-render --test projection gpu_resize_preserves_caller_projection -- --ignored
cargo test --release --locked -p deadlib-render --test vulkan_paced preview_application_pixels -- --ignored --nocapture
```

For keyboard and screenshot checks, point the existing verification scripts
at the paired binaries. The screenshot script needs a private Weston
instance with debug capture enabled and a socket named `test-*`.

```sh
export CARGO_TARGET_DIR="$PWD/target/unix-reference/verify"
mkdir -p "$CARGO_TARGET_DIR/release"
for kind in window framebuffer; do
    cp "target/unix-reference/$kind-cycles" "$CARGO_TARGET_DIR/release/$kind-reference"
done
python3 tools/window-reference/keyboard.py
python3 tools/framebuffer-reference/capture.py
```
