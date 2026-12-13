# Unix software presentation, 2026-12-13

Compared with `819985e2d`. The two implementations use the same window crate, rasterizer and compiler settings. Only the Unix presentation layer changed. Linux and FreeBSD lost eight direct Cargo dependencies here. The full application's normal dependency graph went from 63 to 40 external package versions on Linux x86-64 and 64 to 41 on FreeBSD x86-64. The workspace lockfile lost 17 packages. Other targets and development dependencies still use some of the removed packages.

The replacement builds with the system C compiler, X11 protocol and XCB headers, and Wayland client headers. At runtime it uses the host's XCB and Xlib bridge or Wayland client library. No extra XCB SHM library is required. Shared pixel storage uses sealed anonymous files with a POSIX shared memory fallback.

## Coverage

The existing probe presented 32 frames at 320x240, 513x257 and 96x72 on each implementation. Xvfb readback checked four frames on each X11 path. Independent screenshots from private headless Weston sessions matched the RGB pattern at all 215,553 pixels across those three sizes on each implementation. The harness also compares the error messages for three oversized dimensions and checks that both implementations remain Send and Sync.

The tests cover real protocol traffic on virtual displays. Physical displays, remote X servers, native FreeBSD and game FPS were outside the measurements. The FreeBSD x86-64 and Linux arm64 cross-checks covered Rust only. Target C toolchains were unavailable.

## Cost per operation

Debian under WSL2, Xeon E5-2696 v4, Rust 1.100.1, release with opt-level 3, LTO and panic abort. CPU 6 ran the client, CPU 2 the display server. Xvfb ran at 1280x720x24 with MIT-SHM enabled or disabled. Weston used its headless Pixman renderer and desktop shell at 240 Hz.

Each row reports the median of 64 paired batches alternating which side ran first. Hardware cycles cover the calling thread in user mode. Elapsed microseconds include kernel time, server waits, scheduling and Wayland buffer release. X11 batches ended with a geometry query to drain outstanding requests. Wayland used separate windows to keep one side from releasing the other's buffer. A second run reversed the window order, with 32 pairs in each order.

Create covers a new surface on an existing window, a 320x240 fill, present and drop. Grow covers creation and four presentations at 320x240, 513x257 and twice at 854x480, then drop. Present changes one pixel and submits the whole buffer. Fill writes every pixel. Resize alternates two frames each at 320x240 and 513x257 with capacity already available. Batch sizes were 4 for creation and growth, 32 for 320x240, and 16 otherwise.

| Path | Operation | Old cycles | New cycles | Change | Old us | New us |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| X11 SHM | Create, fill and drop | 181,102 | 138,079 | -23.8% | 1,062.6 | 750.6 |
| X11 SHM | Create, grow and drop | 189,361 | 129,250 | -31.7% | 4,448.4 | 4,099.1 |
| X11 SHM | Present 320x240 | 15,640 | 13,831 | -11.6% | 186.2 | 188.7 |
| X11 SHM | Present 854x480 | 16,423 | 14,116 | -14.0% | 303.7 | 301.4 |
| X11 SHM | Fill and present 854x480 | 403,588 | 399,460 | -1.0% | 451.4 | 449.5 |
| X11 SHM | Resize and present | 15,021 | 12,845 | -14.5% | 175.7 | 177.6 |
| X11 wire | Create, fill and drop | 153,957 | 132,574 | -13.9% | 726.2 | 599.1 |
| X11 wire | Create, grow and drop | 418,540 | 388,307 | -7.2% | 2,952.2 | 2,849.1 |
| X11 wire | Present 320x240 | 7,379 | 6,522 | -11.6% | 127.4 | 127.3 |
| X11 wire | Present 854x480 | 14,900 | 14,324 | -3.9% | 717.8 | 716.3 |
| X11 wire | Fill and present 854x480 | 306,389 | 302,118 | -1.4% | 699.0 | 693.4 |
| X11 wire | Resize and present | 18,496 | 17,548 | -5.1% | 209.4 | 206.3 |
| Wayland | Create, fill and drop | 249,648 | 180,957 | -27.5% | 677.6 | 667.6 |
| Wayland | Create, grow and drop | 327,651 | 189,872 | -42.1% | 1,386.4 | 1,310.5 |
| Wayland | Present 320x240 | 38,986 | 28,499 | -26.9% | 5,211.2 | 5,236.2 |
| Wayland | Present 854x480 | 39,640 | 28,489 | -28.1% | 5,318.9 | 5,329.6 |
| Wayland | Fill and present 854x480 | 435,806 | 435,770 | 0.0% | 5,342.2 | 5,305.4 |
| Wayland | Resize and present | 57,209 | 37,114 | -35.1% | 5,259.4 | 5,228.0 |

All three paths used fewer cycles for presentation and resize. The full-frame fill was close to parity. Wayland's fill result followed window order, with +14.5% for one order and -15.7% when reversed. The balanced result differed by less than 0.1%. Small elapsed differences in both directions are visible even where client CPU work fell. These data do not establish lower wall time in every case.

An earlier X11 wire experiment sent unchecked images with direct reply discard. It used fewer cycles but increased elapsed time during repeated resizes. The final implementation uses checked image requests with explicit reply discard as in the original. A separate 64-pair check before the window order test measured 13.4% fewer presentation cycles on X11 SHM and 8.5% fewer on wire at 854x480.

## Allocations and growth

Values are allocation calls / requested bytes per operation. Rust and glibc were counted in separate builds. The glibc totals include Rust and native libraries on the calling thread. They exclude mapped pages, kernel buffers and server memory. The two columns of counters must not be added together. Counts cover 32 create or grow operations, 256 small frames and 128 of each other frame type after warmup.

| Path | Operation | Rust old | Rust new | Total old | Total new |
| --- | --- | ---: | ---: | ---: | ---: |
| X11 SHM | Create, fill and drop | 31 / 3,166 | 0 / 0 | 52 / 3,782 | 17 / 504 |
| X11 SHM | Create, grow and drop | 53 / 3,826 | 0 / 0 | 90 / 4,906 | 33 / 968 |
| X11 SHM | Steady frame | 4 / 140 | 0 / 0 | 8 / 252 | 4 / 112 |
| X11 wire | Create, fill and drop | 21 / 310,154 | 1 / 307,200 | 33 / 310,498 | 11 / 307,496 |
| X11 wire | Create, grow and drop | 30 / 310,706 | 1 / 307,200 | 45 / 311,146 | 14 / 307,592 |
| X11 wire | Steady frame | 3 / 184 | 0 / 0 | 4 / 216 | 1 / 32 |
| Wayland | Create, fill and drop | 94 / 3,658 | 0 / 0 | 162 / 14,290 | 64 / 10,240 |
| Wayland | Create, grow and drop | 113 / 6,674 | 0 / 0 | 241 / 25,890 | 121 / 18,536 |
| Wayland | Steady frame | 0 / 0 | 0 / 0 | 7 / 892 | 7 / 892 |
| Wayland | Resize and present | 6 / 696 | 0 / 0 | 20 / 2,456 | 13 / 1,664 |

Both steady sizes and the full fill have the same per-frame allocation counts within a path. X11 warm resizing also matches its steady frame. The replacement had zero steady reallocations, zero growth and zero net live Rust bytes in each batch. The old X11 SHM path grew by 4,064 bytes over 256 small frames and another 4,096 bytes over 128 filled frames. Wayland creation went from three Rust reallocations and 896 bytes of growth to zero. The Wayland growth sequence went from five Rust reallocations and 3,680 bytes of growth to zero.

Both wire implementations grew the pixel vector twice by a combined 1,332,480 bytes per growth sequence. Both shared paths keep the original power-of-two capacity policy. Each mapping grew from 512 KiB to 1 MiB to 2 MiB. X11 uses one mapping and Wayland uses two. Shrinking a window retains capacity.

## Reproduction

Run from the root with the reference commit and its Cargo sources available locally. The script creates an isolated project under `target/framebuffer-reference`. Use a fresh display for each run. For Wayland, start a private headless Weston instance, set `WAYLAND_DISPLAY` and unset `DISPLAY`. For screenshots only, use a test socket named `test-*` with Weston's debug protocol enabled, `weston-screenshooter` on PATH and system libpng16 available. The screenshot tool deletes temporary images after reading.

```sh
cargo test --locked --offline -p deadlib-render-backend-software
cargo run --locked --offline -p deadlib-render-backend-software --example framebuffer_probe
python3 tools/framebuffer-reference/run.py --build-only
bin=${CARGO_TARGET_DIR:-target/framebuffer-reference/target}/release/framebuffer-reference
taskset -c 2 xvfb-run -a -s '-screen 0 1280x720x24' taskset -c 6 "$bin" 64
taskset -c 2 xvfb-run -a -s '-screen 0 1280x720x24 -extension MIT-SHM' taskset -c 6 "$bin" 64
taskset -c 6 "$bin" 32 normal
taskset -c 6 "$bin" 32 reverse
python3 tools/framebuffer-reference/capture.py
```

For counters, repeat the build with `--allocations` or `--system-allocations` and run the same binary on each display. The counter builds choose their own batch sizes. The optional `--baseline` build compares the old code with itself.
