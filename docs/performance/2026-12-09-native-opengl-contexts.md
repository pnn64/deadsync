# Native OpenGL window contexts (remove glutin)

Baseline: `2a8875575`, glutin 0.32.3. This pass replaces only the context,
surface and presentation plumbing inside `deadlib-render-backend-gl`.
Glow, shader compilation, draw scheduling, texture and mesh upload, frame
back-pressure and the renderer's modern/legacy paths are unchanged.

## Behavior and ownership contract

- Windows: the original `Wgl(None)` path already used legacy WGL
  creation, not the ARB bootstrap. Request the same RGB8, alpha0,
  depth24, stencil0, double-buffered window format and create the
  compatibility context using the same system entry points. Keep the
  existing optional `GLUTIN_WGL_OPENGL_DLL` symbol-loader override.
  Acquire one device context instead of multiple temporary device
  contexts/configuration wrappers; respect the window's existing pixel
  format when recreating the renderer. Release the current context and
  device context before the owned window drops.
- EGL (Linux/BSD): preserve Xlib/XCB visual matching, X11 platform/legacy
  and Wayland platform display and window-surface creation, desktop GL
  3.3 core followed by ES 3.0 fallback, EGL debug attributes when
  available, double buffering and native Wayland resize. Resolve only
  the required EGL/window entry points through the existing
  dependency-free OS loader. The first matching sorted config is still
  selected; an unconstrained visual needs one config, and an X visual
  uses a small stack prefix with the full-list fallback. Reference-
  tracked displays are terminated; untracked displays are shared EGL
  singletons and cannot safely be terminated by one owner. After
  creation, the render thread owns the current API; the redundant
  per-swap eglBindAPI call is removed.
- macOS: use NSOpenGLPixelFormat and NSOpenGLContext on the AppKit
  event-loop thread, in the same 4.1 core, 3.2 core, legacy profile order
  and pixel-format template. Preserve the high-DPI and layer-backed
  view workaround, drawable resize/update and swap interval. Resolve
  GL functions from the system framework without constructing a
  CoreFoundation string and bundle for every symbol. This uses the
  existing AppKit bindings and dependency-free OS loader.
- The native owner retains the live window, which also closes an
  existing lifetime hole in the standalone renderer tests: the old
  test passed its only window reference to init and subsequently
  failed to swap with Win32 error 6. The native tests now pass without
  an external window keep-alive.
- On Windows, the startup setting formerly called wglSwapIntervalEXT
  directly, but live changes went through glutin's uninitialized WGL
  extension table and could fail even when the driver supported the
  extension. Cache the actual optional extension pointer and use it
  for both startup and live changes. Unsupported swap control still
  reports a warning. The Windows test verifies requested intervals
  through wglGetSwapIntervalEXT on the tested driver.
- No new third-party dependencies or native wrapper crate. The
  workspace lock removes glutin, glutin_egl_sys, glutin_glx_sys,
  glutin_wgl_sys, gl_generator, khronos_api, cgl and xml-rs. Glow
  and platform window handle/AppKit dependencies remain as before.

## Performance

The primary target is context/renderer initialization, with the
steady-state draw/present latency and framebuffer contents retained.
The native Windows swap invokes the same GDI SwapBuffers operation
that the previous wrapper dispatched to; a large FPS increase is not
expected when the driver determines presentation latency.

Windows x64 MSVC Rust 1.100.0, fat LTO, static CRT, Intel Xeon E5-2696
v4, NVIDIA GeForce GTX 1650 SUPER, driver 610.88 (desktop OpenGL 4.6).
The release unit benchmark creates 14 hidden 320x240 windows in each
process (two warmups), times native context creation including glow
loading, then initializes the real renderer and records 2,400
uncapped clear/draw/swap frames. The clear pixels match
`[64, 127, 191, 255]`. Nine alternating baseline/candidate process
pairs, median times and paired median reduction:

| Workload | Old / native | Reduction |
| --- | ---: | ---: |
| Context creation | 16.470 / 15.362 ms | +5.04% |
| Full renderer init | 93.252 / 88.628 ms | +5.04% |
| Frame median | 668.0 / 680.4 us | -2.39% |
| Frame p95 | 870.6 / 861.9 us | +2.69% |
| Present median | 665 / 678 us | -2.40% |

The GPU/desktop swap samples vary much more than the wrapper cost.
To distinguish driver/scheduling noise, independently built the old
and native modules into the same executable, running both backends
against identical hidden windows and frame data. The old crate is an
exact Git snapshot; its package name and local dependency paths are
changed only to permit co-linking. The two implementations have the
same feature-resolved shared dependencies. One cold pair is excluded
and seven alternating warm pairs use 400 frames per workload.
The benchmark compares the complete framebuffer bytes for both a
clear-only frame and a 200-triangle mesh frame in every pair, not
only a pixel sample.

On Windows, the first same-executable layout showed initialization
+4.04%, clear median +0.69%, mesh median -0.24%, clear p95 -2.86%,
mesh p95 -0.92%. A second layout includes per-thread cycle
measurements and old/old control pairs. Linux is Debian WSL2 on
the same host, Mesa software rendering through the WSLg X11
display, pinned logical CPUs 8/9, LP_NUM_THREADS=2, Rust 1.100.1.
Linux's first non-instrumented layout gave +3.25% paired renderer
initialization, +0.15% clear, -0.02% mesh, +2.30% clear p95 and
+3.14% mesh p95. The second layout gives the following paired
median elapsed-time reductions (positive is faster):

| Workload | Windows old/old | Windows old/new | Linux old/old | Linux old/new |
| --- | ---: | ---: | ---: | ---: |
| Renderer initialization | -0.69% | +3.74% | +1.11% | +7.26% |
| Clear median | +0.79% | -1.07% | -3.11% | +2.62% |
| Clear p95 | +0.01% | -2.59% | -0.96% | +1.31% |
| Mesh median | +1.57% | -0.86% | -0.38% | +0.97% |
| Mesh p95 | +3.52% | -2.85% | +0.85% | +0.68% |
| Clear thread cost | +0.67% | -0.54% | -2.52% | +2.69% |
| Mesh thread cost | +0.36% | -0.22% | -0.28% | +1.16% |

Thread cost is QueryThreadCycleTime on Windows and thread CPU
nanoseconds on Linux. Absolute Windows thread-cycle counts varied
between processes (driver wait behavior); paired ratios within a
process are comparable. Old/old Windows clear median paired
variation ranged from -5.7% to +6.1%, and clear p95 from -8.5%
to +5.7%. The small Windows draw/present differences are not a
repeatable meaningful regression, nor is this a claim of higher
Windows FPS. Context initialization has a repeatable positive
median; EGL eliminates redundant work and has positive medians
in the software-rendering control layout. Retain the implementation
on the initialization improvement and frame parity, not on a
claim that every driver or frame timing improves.

Artifacts: `target/glutin-native-ab` (baseline Git archive and
executables, `paired-windows/` and `paired/` standalone A/B harness
manifests, locks and source, `compare.py`, sample logs,
`paired-v1.csv`, `windows-paired-v1.csv`, `linux-final.csv`,
`windows-control.csv`, `windows-final.csv`, `linux-control.csv`,
`linux-final-control-layout.csv`). The Linux A/B harness is a
standalone shared dependency resolution; the separate Linux crate
tests use the workspace lock. The production workspace has no
comparison crates or dependencies.

The tracked Windows/Linux driver benchmark is runnable with:

```powershell
cargo test --release --locked -p deadlib-render-backend-gl --lib native_context_bench::native_context_release_benchmark -- --exact --ignored --nocapture --test-threads=1
```

## Validation

- Locked offline Windows x64 application check and release GL unit
  tests pass (8 ordinary tests).
- Windows NVIDIA hardware: recreate a context on the same window,
  native resize, swap, WGL swap-control interval checks, and both
  existing vertex/mesh rendering tests pass. The interleaved
  rendering test compares 144 screenshots (pixel snapshot FNV-1a
  aadd2b0c1a62a411). Windows i686 linked and ran 8 unit tests plus
  both native WGL context-lifetime/swap tests successfully.
- Linux workspace-lock release unit tests pass (9 ordinary tests).
  Hidden X11 EGL context recreate/resize/present and forced ES 3.0
  fallback pass. Forced ES 3.0 full framebuffer A/B matches on
  clear and mesh frames. Wayland context creation, recreation,
  native resize and GL clear pass without submitting a buffer
  (avoids mapping a visible window on the user's desktop).
- macOS aarch64 cross-target type check passed; there is no macOS
  driver on this machine to test runtime or measure performance.
  FreeBSD cross-check on this Windows host was blocked before
  compiling the backend by the existing libdbus-sys/pkg-config
  requirement. The EGL backend itself is exercised on Linux.
- Architecture guard confirms all glutin context crates and GL
  binding generator are absent from Cargo.lock.
