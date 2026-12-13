# Native window and display handles, 2026-12-13

The reference is `deadlib-window` at `2a4a11864` with `raw-window-handle` 0.6.2. The replacement keeps the `deadlib_window::raw_window_handle` import path and uses local types. External code that explicitly requires the upstream crate's trait or type identity needs an adapter. All in-tree renderers use the window crate's interface.

Windows now retains the executable module handle obtained during window class registration. Creation and handle reads use this process-wide value. The change adds no field to a window or its heap storage. X11, Wayland and AppKit keep the original handle selection, borrowing rules and thread checks.

The normal dependency graph lost one external package on each checked target. Windows x64 went from 52 to 51, Windows 7 x64 from 39 to 38, Linux x64 from 38 to 37, FreeBSD x64 from 39 to 38 and macOS arm64 from 53 to 52.

## Measurements

The isolated reference build compiles both implementations for the same live window. It runs on CPU 6 of a Xeon E5-2696 v4, with Rust 1.100.0 on Windows x64 and 1.100.1 on Debian x64 under WSL2. The release builds use opt-level 3, LTO and panic abort. Windows uses QueryThreadCycleTime. Linux uses perf_event_open on the calling thread, excluding kernel and hypervisor cycles.

The table reports median cycles and elapsed nanoseconds per operation across two runs of 256 alternating pairs each, with 65,536 operations per batch after warmup. The individual window and display cases materialize the full raw record. The renderer pair reads both borrowed handles and extracts the native fields together. This lets the compiler avoid materializing unused fields, so pair costs are independent of the sum of the individual rows.

| Backend | Read | Old cycles | New cycles | Change | Old ns | New ns |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Win32 | Window | 7.898 | 3.952 | -49.96% | 3.612 | 1.813 |
| Win32 | Display | 1.594 | 1.594 | 0.00% | 0.746 | 0.745 |
| Win32 | Renderer pair | 7.898 | 2.599 | -67.09% | 3.627 | 1.198 |
| X11 | Window | 6.821 | 6.821 | 0.00% | 2.321 | 2.320 |
| X11 | Display | 7.071 | 7.070 | -0.01% | 2.387 | 2.375 |
| X11 | Renderer pair | 2.253 | 2.252 | 0.00% | 0.837 | 0.834 |
| Wayland | Window | 5.212 | 5.211 | -0.02% | 1.914 | 1.915 |
| Wayland | Display | 5.227 | 5.226 | -0.02% | 1.929 | 1.927 |
| Wayland | Renderer pair | 3.409 | 3.409 | -0.01% | 1.276 | 1.276 |

The Win32 renderer pair used fewer cycles in all 512 pairs. The Linux differences and Windows display-only difference were within measurement noise. This measures handle access, usually during surface setup. It makes no prediction about gameplay FPS.

Separate allocation builds measured 1,000 reads per implementation, case and backend. Both versions recorded zero Rust allocations, bytes, reallocations, growth, net live bytes and peak bytes for every case. The combined glibc probe on Linux also recorded zero calls, bytes, reallocations and growth. The measurements exclude window creation, validation and reporting.

## Validation

- Compared constructors, conversions, formatting, hashes, sizes and alignments across all 16 raw window variants and 13 raw display variants, plus both error messages. These checks cover the sampled compilers and targets. Rust layout is not a stable binary interface.
- Compared live window and display values and renderer pairs on Win32, Xvfb and headless Weston. The Vulkan probe created, queried and destroyed 32 surfaces on each and rejected invalid handles. The software probe presented 32 frames across three sizes on each Linux path, with X11 readback.
- Window, render, Vulkan and software library tests passed on Windows and Linux. The renderer passed Rust cross-checks for Windows 7 x64 with nightly build-std, FreeBSD x64, Linux arm64 and macOS arm64. Those targets were not run natively.

## Reproduction

Run from the root with the reference commit and Cargo sources available locally. The script creates an isolated project under `target`. If CARGO_TARGET_DIR is set, use its release directory for the executable. Repeat the timed invocation twice on each backend.

```powershell
py tools/handle-reference/build.py
$process = [System.Diagnostics.Process]::GetCurrentProcess()
$process.ProcessorAffinity = 64
& target/handle-reference-nt/target/release/handle-reference.exe 256
```

```sh
python3 tools/handle-reference/build.py
bin=${CARGO_TARGET_DIR:-target/handle-reference-posix/target}/release/handle-reference
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET xvfb-run -a taskset -c 6 "$bin" 256
# In a Wayland session
env -u DISPLAY taskset -c 6 "$bin" 256
```

Rebuild with `--allocations` for Rust counters or `--system-allocations` for Linux glibc counters. The optional `--baseline` switch compares the reference implementation with itself.
