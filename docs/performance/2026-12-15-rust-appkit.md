# Rust AppKit, software presentation and OpenGL

The reference is `1877239a7dee7f70585a7b0b344d371bec1da981`. Four
Objective-C sources, the shared desktop header and their build scripts
were replaced by Rust. The system Objective-C runtime still supplies
class registration and dynamic dispatch. No new Cargo dependency is needed.

On the window path, geometry callbacks collect the AppKit values first
and publish the batch under one lock. The pump reuses an immutable past
deadline. The renderer resolves fixed methods on its private context and
layer at creation. This assumes their runtime method implementations do
not change during the object's lifetime. The software renderer keeps
the explicit Core Animation transaction and transfers each frame's pixel
allocation to its data provider. Publishing an image does not copy pixels.

## Method

The native probe links the reference and the current Rust modules into one
optimized executable. Each pair alternates which implementation runs first.
It runs on the AppKit thread with two hidden windows and uses the same
event sink. Each side creates a real OpenGL context. Timing uses the same
current context for both wrappers, avoiding context switches. The panel
case reuses a real open panel and substitutes a cancel response without
showing it. The icon case tries a missing file.

Measurements used an Intel Core i5-4260U Mac running macOS 11.7.11,
rustc 1.100.0 and Apple Clang 13. The cycle counter is process-wide
`ri_cycles` from `proc_pid_rusage`. It includes framework background work
in this process and excludes the window server and GPU. These measurements
cover warmed operations. Startup, class registration, live display capture,
physical hotplug, a completed interactive folder selection and gameplay
frame pacing were outside the benchmark. Apple Silicon was compile-checked.

## Cycles

Five fresh processes ran 128 pairs each. Columns show median cycles per
operation across all 640 pairs. The percentage is the median of the
within-pair changes, so it can differ from the ratio of the two medians.
A negative value favors Rust. The last column gives the range of the five
per-process median changes.

| Operation | Objective-C | Rust | Paired change | Run range |
| --- | ---: | ---: | ---: | ---: |
| Panel setup and cancel | 9,344.5 | 9,164.4 | -1.87% | -2.07% to -1.53% |
| Missing icon | 86,538.5 | 84,869.1 | -1.19% | -2.46% to -0.10% |
| Enumerate displays | 1,496,116.4 | 1,475,956.8 | -1.96% | -2.39% to -1.51% |
| Key down | 906.9 | 719.4 | -20.31% | -22.28% to -18.55% |
| Geometry callback | 4,889.7 | 3,838.9 | -21.10% | -21.65% to -20.18% |
| Show cursor (already visible) | 157.7 | 65.4 | -58.69% | -59.67% to -58.37% |
| Poll | 30,406.1 | 30,343.2 | -0.21% | -0.62% to +0.28% |
| Wake and poll | 510,330.1 | 509,137.4 | -0.30% | -0.68% to +0.00% |
| Publish 320×240 | 5,539.5 | 5,470.0 | -1.16% | -2.98% to +0.48% |
| Publish 854×480 | 5,582.7 | 5,452.8 | -2.29% | -3.17% to -1.02% |
| Allocate and publish four sizes | 1,038,742.9 | 1,035,833.2 | +0.10% | -0.63% to +0.85% |
| GL swap interval | 6,307.0 | 6,258.4 | -0.90% | -1.14% to -0.71% |
| GL update | 257,919.2 | 257,796.5 | -0.01% | -0.07% to +0.07% |
| GL swap | 644,973.6 | 647,434.8 | -0.01% | -0.31% to +0.11% |

The largest savings were in repeated cursor commands, key events and
geometry callbacks. At 854×480 every run favored Rust for publication.
The four-size test also includes fresh buffer allocation and release.
It was the only positive pooled paired change (+0.10%). Rust used fewer
cycles in 316 of 640 pairs there, and its standalone median was lower.
This is too close to call. The results do not prove a strict zero-regression
bound. GL update and swap also varied on either side of parity. Two runs
that overlapped with compilation were replaced before summarizing.

## Allocations and growth

A separate binary uses the repository's Rust allocator counter. Both sides
had zero Rust reallocations and zero requested growth across every batch.
The Rust counts matched throughout. The missing-icon path creates one
26-byte path per attempt. Publication alone has zero Rust allocations.
The resize sequence includes a newly owned, zeroed pixel allocation for
each of four sizes, from 96×72 to 854×480. Four sequences required 16
allocations and 10,007,568 requested bytes on each side.

A second pass measures system allocator calls on the main thread through
`malloc_logger`, including AppKit and the Rust allocator. The columns below
are medians over 16 batches, with positive realloc growth counted separately
from initial requests. The logger tracks previous sizes in a fixed table
and reports an unknown when it cannot account for a reallocation. It
does not measure resident memory, graphics memory or background threads.

| Batch | Operations | ObjC calls | Rust calls | ObjC bytes | Rust bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Panel setup and cancel | 32 | 32 | 32 | 1,536 | 1,536 |
| Missing icon | 32 | 1,184 | 1,184 | 70,592 | 70,592 |
| Enumerate displays | 8 | 1,458 | 1,426 | 162,752 | 160,520 |
| Key down | 4,096 | 4,104 | 4,104 | 163,840 | 163,840 |
| Geometry callback | 256 | 771 | 771 | 69,632 | 69,632 |
| Show cursor (already visible) | 512 | 0 | 0 | 0 | 0 |
| Poll | 128 | 768 | 768 | 26,624 | 26,624 |
| Wake and poll | 32 | 608 | 608 | 45,312 | 45,312 |
| Publish 320×240 | 128 | 768 | 768 | 88,064 | 88,064 |
| Publish 854×480 | 128 | 768 | 768 | 88,064 | 88,064 |
| Allocate and publish four sizes | 4 | 112 | 112 | 10,018,576 | 10,018,576 |
| GL swap interval | 512 | 0 | 0 | 0 | 0 |
| GL update | 128 | 256 | 256 | 8,192 | 8,192 |
| GL swap | 16 | 144 | 144 | 16,256 | 16,256 |

Only the missing-icon case had reallocations. Both sides recorded 32 per
batch and 7,680 bytes of growth. No reallocation had an unknown size.
Display enumeration saved 32 median system allocations in eight calls.
All other system allocation counts and initial requested bytes matched.

## Behavior

- The macOS release library runs passed 7 window, 38 platform and 36
  software tests. Two software tests were ignored. Both implementations
  presented 32 frames through the framebuffer example at three sizes.
- The paired probe compared screen names, IDs, physical geometry, scale,
  refresh rates and modes. The display used negative signed I/O mode IDs.
  Reporting preserves their sign extension to 64 bits. Selection compares
  the low 32 bits as in the original implementation.
- Keyboard, modifier, text, repeat, move, resize, cursor, transparency,
  close and minimize callbacks produced matching traces. The compositor
  input was compared byte for byte at 320×240, 513×257, 96×72 and 854×480.
  Both child layers tracked fractional bounds and contents scale.
- A separate worker-thread smoke test exercised synchronous folder
  cancellation, wakeup, asynchronous window destruction and a subsequent
  main-queue operation. The close ran before the final cancellation.
- The OpenGL path of `crates/deadlib-render/tests/projection.rs` was run
  as a temporary main-thread example on both sides, omitting the Linux
  and Windows thread override and Vulkan. The original coverage checks
  passed and all RGBA bytes hashed identically (FNV-1a, in row order).

| OpenGL size | Both builds |
| --- | --- |
| 80×60 | `664ee6120f93ade5` |
| 120×80 | `3b931a428105d0c5` |
| 160×90 | `488cbd3fb6e04ae5` |
| 240×60 | `af0ecf93948f0bb5` |

## Reproduction

Run in a logged-in Mac desktop session with the reference commit available
locally, the Apple command line tools and Rust installed. The probe opens
an application and activates it. Heap instrumentation requires a system
that exports `malloc_logger` with no other logger installed. The counter
checks a known allocation and reallocation before sampling.

```sh
python3 tools/appkit-reference/macos.py
python3 tools/appkit-reference/macos.py --rust-heap
b=target/appkit-native
for i in 1 2 3 4 5; do "$b/probe" cycles 128 > "$b/cycles$i.csv"; done
"$b/probe" heap 16 > "$b/heaps.csv"
"$b/probe-rust-heap" > "$b/rust.csv"
python3 tools/appkit-reference/report.py "$b"
```

With a separate source export, add `--reference /path/to/1877239a7` to
both Python commands. The historical Linux wrapper comparison in
`build.py` remains pinned to the original Objective-C files.
