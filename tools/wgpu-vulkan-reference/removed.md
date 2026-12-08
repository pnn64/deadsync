# Pass 11: remove WGPU from the game workspace

The independently validated native Vulkan renderer developed in passes
1â€“10 is now permanent. The WGPU renderer crate, public WGPU backend
variants, reference-only dispatch, opt-in features and preview environment
switch were removed. There is no WGPU executable path left in the current
source tree. The original independently implemented Vulkan/OpenGL/Metal/
Software backends were not replaced or retuned.

## Renderer selection and configuration migration

The standard build is now the native-only build, with no feature arguments:

```sh
cargo build --locked --release --bin deadsync
```

The renderer menu offers OpenGL, the original Vulkan where supported,
native Metal on macOS, Vulkan (paced) on 64-bit Windows (excluding Win7)
or Linux, and Software. Vulkan (paced) is the former independent native
preview of the WGPU-style synchronization/resource policy. It uses the
same previously tested implementation and the same SPIR-V binaries.

Retired saved renderer names and their aliases are accepted at config load.
The next config save writes the canonical native name.

| Old setting | Native setting |
|---|---|
| Vulkan (wgpu) | Vulkan (paced) on supported Windows/Linux; original Vulkan on other Vulkan-capable targets; OpenGL on 32-bit/Win7 |
| OpenGL (wgpu) | OpenGL |
| Metal (wgpu) | Metal on macOS |
| DirectX / DX12 | OpenGL (there is no independent D3D12 renderer) |

Existing `Vulkan`, `Metal`, `OpenGL` and `Software` choices retain their
meaning. The default configuration remains OpenGL. The strict
`--perf-case` config validator also accepts the former names, so archived
benchmark templates remain usable.

## Dependency and shader ownership

The root lockfile contains 550 package/version entries versus 586 before
the migration (36 removed, zero added). The standard application's
normal/build graph now contains 276 packages on Windows x64 and 321 on
Linux x64. Every WGPU package, Naga, the WGPU backend crate, GPU Allocator
and Pollster are absent from the entire game lockfile. The old reference
executables and historical benchmark reports can be used independently
without keeping the renderer in the workspace:

```sh
python tools/wgpu-vulkan-reference/check-native-graph.py x86_64-pc-windows-msvc x86_64-unknown-linux-gnu
```

The four original WGSL sources for the paced renderer have moved beside
their eight checked-in SPIR-V modules in `src/paced`. The pinned offline
Naga writer has moved into the already isolated `tools/vulkan-shaders`
developer workspace as an optional generator. Its `--check` run verifies
all eight generated modules are byte-for-byte identical. It contains no
WGPU dependency and is never part of the game build. The shader CI job
checks both native shader sets and rejects WGPU/runtime shader compilers
from the game workspace.

## Verification setup

The pass-10 Windows and Linux reference test executables were preserved
before deleting the WGPU crate. The new `vulkan_paced` test harness retains
the original reference test filters for apples-to-apples comparison:

```sh
cargo test --locked --profile local -p deadlib-render --test vulkan_paced --no-run
python tools/wgpu-vulkan-reference/compare-app.py <preserved-full-test> --native-only-binary <new-paced-test> --frames 512 1024
python tools/wgpu-vulkan-reference/compare-adapter.py <preserved-full-test> --native-only-binary <new-paced-test> --runs 5
```

Only the reference executable includes WGPU. The production candidate
uses normal build settings and requires no preview environment variable.

## Revalidation after deletion

Windows x64, Rust 1.100.0, ThinLTO local profile, GTX 1650 SUPER
driver 610.88. Five alternating fresh-process backend initialization
runs after cache priming (milliseconds):

| Renderer | Median | Min | Max |
|---|---:|---:|---:|
| Preserved WGPU | 609.737 | 600.817 | 655.944 |
| Prior native-only executable | 459.942 | 454.432 | 464.877 |
| Final paced executable | 459.380 | 455.861 | 526.201 |

The first-frame digest `0ab5a569794fb103` and physical adapter
10de:2187 at 0000:03:00.0 agreed. The new startup median is essentially
unchanged from the previous native-only build.

All 627 application captures matched the preserved WGPU reference
byte-for-byte. The following frame intervals are milliseconds, with
alternating 512 and 1024 samples per mode/workload; all 12,288 frames
per renderer submitted.

| Workload | Mode | WGPU p50 | Paced p50 | WGPU p99 | Paced p99 | WGPU max | Paced max |
|---|---|---:|---:|---:|---:|---:|---:|
| AFT | Mailbox | 0.718 | 0.423 | 0.983 | 0.691 | 2.189 | 0.974 |
| AFT | Mailbox + pressure | 0.730 | 0.436 | 1.023 | 0.691 | 2.453 | 1.480 |
| AFT | Immediate | 0.725 | 0.426 | 1.071 | 0.708 | 2.230 | 1.808 |
| AFT | FIFO | 4.164 | 4.167 | 4.381 | 4.428 | 5.041 | 6.243 |
| Video | Mailbox | 0.807 | 0.478 | 1.160 | 0.653 | 2.064 | 0.854 |
| Video | Mailbox + pressure | 0.812 | 0.482 | 1.181 | 0.649 | 2.132 | 0.845 |
| Video | Immediate | 0.782 | 0.477 | 1.071 | 0.642 | 1.222 | 0.734 |
| Video | FIFO | 4.167 | 4.166 | 4.386 | 4.721 | 4.474 | 6.751 |

Uncapped medians are 39â€“41% shorter and p99 improves in all uncapped
cases. Both FIFO medians remain at 240 Hz, with somewhat higher paced
tails in this comparison. This is not a claim of identical stutter
rates on all drivers. The user explicitly chose to retire WGPU after
the prior parity/performance passes.

Windows native texture lifecycle and allocator pressure tests both
passed with Vulkan synchronization validation enabled, on both the
timeline-semaphore path and forced fence fallback (four live runs).
The 4,608 resident assets produced 4,629 live allocation tokens in
four Vulkan memory blocks, and re-use/retirement assertions passed.

On WSL Debian x64 with software Vulkan (same Xvfb/Weston setup as
pass 9), another 627 byte-identical comparisons passed per window
system. A 256-frame/mode smoke run submitted all 2,048 frames per
backend per display. All X11 medians and six of eight Wayland medians
were lower; the two Wayland FIFO medians were within 1%.
The software-driver FIFO and occasional p99 variations remain.

Across Windows, X11 and Wayland: 1,881 exact images and 16,384 measured
frames per renderer after removal. The prior more extensive hardware
and Linux measurements remain recorded in [pass 10](native-only.md).

The Windows x64, Windows x86 and Linux x64 application checks passed.
327 renderer/core/config/theme unit tests and three logging integration
tests passed, as did the three focused architecture guards. The complete
architecture suite reported the same three pre-existing failures
(asset-copy dependency guard, stale noteskin hash dependency guard,
notefield composition boundary guard); 247 passed. No renderer
architecture regression was introduced.

## Standard application build and compatibility

The ordinary Windows x64 optimized executable linked successfully with
no feature flags at 58,920,448 bytes, versus 64,497,664 bytes for the
preserved full WGPU build (8.65% smaller, excluding PDB). This is
essentially the same size as the pass-10 native-only executable. The
retired-config load/save test and remaining native log-filter parity
test passed. Cross-checking the renderer for `aarch64-apple-darwin`
also passed; this is compilation coverage, not a Mac GPU runtime test.
The shell and render integration test targets also type-checked after
the obsolete choices were removed.

The final executable started from the existing Dyscontrolled Galaxy
performance template with `VideoRenderer=Vulkan (wgpu)` and reported
`Video renderer: Vulkan (paced)` / `Vulkan (paced) native backend enabled`.
It entered Gameplay and finished warmup. The window became minimized
during the capture, so the test process was stopped without changing
the desktop focus. No timing result from this interrupted run is used.
The complete shipping-path comparison from pass 10 remains valid
evidence for the same unchanged native rendering implementation.
