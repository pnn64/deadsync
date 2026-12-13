# Direct AppKit bindings, 2026-12-13

The reference is `f88f3f4f3` with `objc2` 0.6.5, the 0.3.2 framework crates and `dispatch2` 0.3.1. The workspace drops 15 packages including `block2`. The normal dependency graph on Apple Silicon goes from 52 external packages to 37. Intel macOS also has 37. The counts on Windows x64 (51), Win7 x64 (38), Linux x64 (37) and FreeBSD x64 (37) stay unchanged.

The platform, OpenGL and software presentation crates compile small Objective-C files using the system compiler and ARC. The platform code dispatches the folder picker synchronously using a stack request. The renderer keeps an owned view and context, with the original 4.1 core then legacy profile search. The software layer observes fractional bounds and contents scale. Core Graphics owns each published pixel buffer through its data provider. Rust keeps the window alive until teardown and keeps both surfaces on the AppKit thread.

## Isolated wrapper measurements

These are **x86-64 wrapper costs under Linux**. They cannot establish native macOS latency, Apple Silicon speed, total framework allocations or gameplay frame rates. Apple frameworks, message execution, main-queue waiting, display synchronization and the compositor are outside the measurement. Cold setup, icon decoding, the panel UI, path copying and framebuffer creation are outside the timed regions.

The reference uses the pinned crates in a separate workspace under `target`. Rust 1.100.0 emits x86_64-apple-darwin assembly with opt-level 3, fat LTO and panic abort. Clang 19 compiles the corresponding native operations with ARC, -O3 and -fomit-frame-pointer. The harness extracts the scalar and pointer ABI functions, removes Darwin unwind directives, initializes selector and class references for warm calls, and reassembles them for Linux. It replaces the panel with the same opaque operation on both sides. A shared library supplies the runtime calls and invokes synchronous callbacks inline. Dynamic linkage matters because local static calls can bypass import indirection on only one side. The layer row isolates the transaction around the contents property. The worker row exercises the closure capture and dispatch with a simulated panel returning an integer.

On CPU 6 of a Xeon E5-2696 v4, Debian x64 under WSL2, Linux `perf_event_open` counts hardware thread cycles excluding kernel and hypervisor time. Results give medians per operation over two runs of 192 paired batches each, alternating which side runs first. Each batch contains 65,536 operations after warmup. Wins count pairs with fewer cycles.

| Wrapper | Old cycles | New cycles | Change | Old ns | New ns | Wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| OpenGL flush | 22.07 | 19.03 | -13.8% | 8.07 | 6.91 | 369/384 |
| OpenGL update | 13.04 | 7.03 | -46.1% | 4.93 | 2.61 | 377/384 |
| OpenGL swap interval | 23.03 | 22.01 | -4.4% | 8.37 | 7.92 | 348/384 |
| Layer contents transaction | 30.07 | 24.02 | -20.1% | 10.86 | 8.63 | 380/384 |
| Folder dispatch on main thread | 29.01 | 28.02 | -3.4% | 10.42 | 10.07 | 380/384 |
| Folder dispatch on worker | 64.07 | 37.03 | -42.2% | 23.37 | 13.36 | 383/384 |

## Allocation behavior

A separate instrumented executable measured 1,000 calls per wrapper after warmup. The timed build calls libc directly. The counting build intercepts the allocation and deallocation of the old boxed worker closure.

| Per call | Old allocations / bytes | New allocations / bytes | Reallocations, both | Growth, both | Old / new peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Worker dispatch | 1 / 24 | 0 / 0 | 0 | 0 B | 24 / 0 |
| Other five wrappers | 0 / 0 | 0 / 0 | 0 | 0 B | 0 / 0 |

All samples ended with zero net live bytes. Outside these wrappers the Rust software renderer still allocates a fresh `4 * width * height` byte buffer per frame, allowing the compositor to retain earlier images. A successful folder selection still copies the filesystem path into Rust-owned storage.

## Checks and limitations

Both Apple targets passed Rust checks of the platform and renderer libraries and tests. The shell check used the existing target-specific pregenerated AWS-LC bindings via a temporary Cargo configuration to skip native cryptography compilation on the Windows host. The full Apple binary could not be built here. The host lacks the Apple SDK and the root Windows build script tries to embed a Windows resource when cross-building.

Clang produced objects for both architectures against local stand-in declarations. An isolated test linked the Objective-C code to simulated framework calls on Linux. It exercised both dispatch branches, cancellation, non-UTF-8 paths, missing and non-file URLs, unexpected responses, icon fallback, OpenGL profile fallback and teardown, observer registration/removal, pixel format and delayed provider release. The simulated calls cannot validate AppKit availability, real KVO notifications, framework ownership or window behavior on a Mac.

## Reproduce

Run the first command on the host with the Intel Mac Rust target, reference commit and cached reference crates. Run the remaining commands from the same checkout on x86-64 Linux with Rust, Clang and hardware cycle counting. Select an available CPU. The extraction depends on the compiler's assembly conventions.

```sh
python3 tools/appkit-reference/build.py --reference
python3 tools/appkit-reference/build.py
taskset -c 6 target/appkit-check/cycles 192
taskset -c 6 target/appkit-check/cycles 192
target/appkit-check/allocations 1
```

Timing CSV rows give case, pair, count, old and new cycles, and old and new elapsed nanoseconds. Allocation CSV rows give case, side, count, allocations, requested bytes, reallocations, growth, net live bytes and peak bytes. Values are totals for each batch.
