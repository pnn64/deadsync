# Pass 10: explicit WGPU-free Windows/Linux build

The native, WGPU-style Vulkan implementation can now be built without
linking the WGPU renderer **or its shader compiler and HAL**. This is a
build opt-out, not a new default. It preserves the full build and the
existing two Vulkan implementations for comparison.

## Build and select

Full reference (all existing renderers; default configuration):

```sh
cargo build --locked --release --bin deadsync
```

Full A/B build (select native Vulkan only when the existing
`DEADSYNC_NATIVE_VULKAN_PREVIEW` environment opt-in is set):

```sh
cargo build --locked --release --bin deadsync --features native-wgpu-vulkan-preview
```

WGPU-free build for 64-bit Windows (not Win7) or Linux:

```sh
cargo build --locked --release --bin deadsync --no-default-features --features native-wgpu-vulkan-preview
```

In both native configurations, select `VideoRenderer=Vulkan (wgpu)`.
That identifier and all its existing aliases remain valid for
configuration compatibility. In the WGPU-free executable the native
Vulkan backend is selected unconditionally for that identifier; no
environment variable is required. The legacy Vulkan, native OpenGL
and Software renderers are unchanged. WGPU OpenGL and DirectX (Windows)
are not linked or offered in this build. A saved configuration requesting
an unavailable renderer reports an explicit initialization error rather
than silently substituting another backend. Select one of the available
renderers in the config before starting the WGPU-free build. The full
build retains all its prior options, including on macOS and 32-bit/Win7.

The root and shell forward the default positive `wgpu-backends` feature
to the renderer facade; disabling that feature removes the optional
reference dependency and its texture/state/dispatch variants at compile
time. The theme uses the same build selection for its ordered renderer
choices, and derives translated menu labels from that list (rather than
maintaining a second index table). No new runtime detection or dispatch
is introduced in the frame loop. The two build modes can coexist;
workspace tests and the lockfile still contain WGPU to retain the
reference implementation.

## Dependency graph

```sh
python tools/wgpu-vulkan-reference/check-native-graph.py x86_64-pc-windows-msvc x86_64-unknown-linux-gnu
```

This compares the application package's normal/build dependency graph,
not the workspace membership or test dependencies. Locked on WGPU
31.0.1, package counts (including first-party packages) are:

| Target | Full | WGPU-free | Removed | Added |
|---|---:|---:|---:|---:|
| Windows x64 | 312 | 276 | 36 | 0 |
| Linux x64 | 353 | 321 | 32 | 0 |

The removed packages include every WGPU component, Naga,
Naga types, GPU allocator and their now-unused transitive dependencies.
The old native backend and this native Vulkan implementation still use
the existing Vulkan bindings and window/platform dependencies.

## Comparison

Build the same optimized facade integration test twice:

```sh
cargo test --locked --profile local -p deadlib-render --features native-wgpu-vulkan-preview --test native_wgpu_preview --no-run
cargo test --locked --profile local -p deadlib-render --no-default-features --features native-wgpu-vulkan-preview --test native_wgpu_preview --no-run
```

Pass the two emitted executable paths to the existing comparison tools.
They explicitly unset the preview variable for the native-only binary,
verify the selected implementation, compare all 627 captures and
present statistics, and alternate the timed workloads.

```sh
python tools/wgpu-vulkan-reference/compare-adapter.py <full-test> --native-only-binary <native-test> --previous <full-test> --runs 5
python tools/wgpu-vulkan-reference/compare-app.py <full-test> --native-only-binary <native-test> --frames 512 1024 2048
<native-test> native_only_renderer_choices --ignored --nocapture --test-threads=1
```

## Windows results

Windows x64, Xeon E5-2696 v4, GTX 1650 SUPER driver 610.88, Rust
1.100.0, optimized local profile (ThinLTO); same 960x540 live Vulkan
surface and 240 Hz display. Five alternating, fresh-process
initializations after priming driver caches selected the same
physical adapter (10de:2187 at 0000:03:00.0) and produced the same
first-frame digest `0ab5a569794fb103`:

| Build/renderer | Median initialization ms | Min | Max |
|---|---:|---:|---:|
| Full / WGPU | 609.512 | 599.769 | 616.687 |
| Full / native preview | 467.361 | 455.666 | 470.378 |
| WGPU-free / native | 471.529 | 465.162 | 479.745 |

Both optimized facade executables use the same rendering workloads and
compiler settings (the WGPU-free executable additionally includes a
renderer-availability test). Their executable sizes (excluding PDBs) are 10,306,560 and
2,726,400 bytes, respectively (73.5% smaller with no WGPU).

All 627 indexed screenshots were equal byte for byte; the native test
also exercised unavailable DirectX and WGPU OpenGL requests and
verified that these are explicitly rejected without substitution.

Frame intervals are milliseconds, with three alternating runs of
512/1024/2048 samples per present mode and workload. All 28,672
frames per implementation submitted; the AFT/video digests matched
(`6a2bf4874cc45977` / `bbd57049db5f743e`).

| Scene | Mode | WGPU p50 | Native p50 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---|---:|---:|---:|---:|---:|---:|
| AFT | Mailbox | 0.714 | 0.431 | 1.571 | 0.740 | 3.574 | 2.766 |
| AFT | Mailbox + pressure | 0.747 | 0.465 | 1.225 | 0.909 | 19.929 | 2.493 |
| AFT | Immediate | 0.756 | 0.445 | 1.946 | 0.941 | 11.514 | 2.956 |
| AFT | FIFO | 4.166 | 4.168 | 4.398 | 4.519 | 7.927 | 7.855 |
| Video | Mailbox | 0.783 | 0.460 | 1.295 | 0.699 | 6.733 | 2.892 |
| Video | Mailbox + pressure | 0.786 | 0.487 | 1.257 | 0.733 | 2.232 | 6.893 |
| Video | Immediate | 0.750 | 0.478 | 1.019 | 0.781 | 2.111 | 29.953 |
| Video | FIFO | 4.166 | 4.166 | 4.375 | 4.489 | 7.180 | 7.165 |

The uncapped medians improved by 36–41%, and uncapped p99 by
23–53%; FIFO is refresh-limited, with slightly higher native p99
intervals in this run. The 29.953 ms Immediate video interval was
outside the draw call: that run's maximum measured draw duration
was 2.856 ms, including acquisition/submit/present. Video Mailbox
+ pressure also had a 6.893 ms interval driven by a longer present
call (6.687 ms). Retain these outliers; they are part of observed
application timing, not discarded samples.

To check whether removing WGPU changes the already-native path,
run the same video fixture with `DEADSYNC_NATIVE_VULKAN_PREVIEW=1`
in the full executable and without it in the WGPU-free executable.
Three paired runs (1024/2048/2048 samples/mode; 20,480 frames per
variant) gave the following interval statistics. A failed full
preview test invocation was retried as a complete pair rather than
treated as a timed sample.

| Mode | Full native p50 | WGPU-free p50 | Full native p99 | WGPU-free p99 | Full native max | WGPU-free max |
|---|---:|---:|---:|---:|---:|---:|
| Mailbox | 0.461 | 0.467 | 0.652 | 0.657 | 1.483 | 1.181 |
| Mailbox + pressure | 0.469 | 0.480 | 0.651 | 0.759 | 1.610 | 3.000 |
| Immediate | 0.457 | 0.463 | 0.684 | 0.687 | 1.490 | 2.578 |
| FIFO | 4.169 | 4.167 | 4.519 | 4.520 | 5.259 | 5.663 |

The large out-of-draw interval did not recur; all measured uncapped
intervals in the follow-up were below one 240 Hz refresh period.
The two native builds have similar medians, not a demonstrated
speedup over the existing opt-in native path. The pressure tail
varies and was higher in the WGPU-free path in the follow-up.
The independent, WGPU-free build is maintained as an explicit
preview, not a blanket claim of equivalent stutter behavior on all
drivers or a default switch.

## Linux results (X11 and Wayland)

Same local profile with Rust 1.100.1 in Debian WSL2 and Mesa 25.0.7
llvmpipe/lavapipe **software Vulkan**, not a dedicated Linux GPU.
See [pass 9](native-linux.md) for the isolated Xvfb/Weston, 960x540
window, CPU affinity and driver settings. No own compile occurred
during the tests; other host activity, including an unrelated WSL
compile, was observed. Native-only initialization and pixel/pacing
checks ran with the preview environment variable unset.

The Linux facade binaries were 15,231,320 and 7,583,248 bytes
(50.2% smaller). First-frame digest `c77d70e8a6640d24` was identical.
Three alternating fresh-process initialization medians after priming:

| Display | Full WGPU ms | WGPU-free ms |
|---|---:|---:|
| X11 | 902.224 | 680.207 |
| Wayland | 927.738 | 713.792 |

All 627 indexed raw screenshots matched precisely on each display
(1,254 comparisons), and all 6,144 frames per backend per display
submitted in the two paired 256/512 sample per-mode runs. The
native-only unavailable-renderer test passed on both surfaces.

| Display | Scene | Mode | WGPU p50 ms | Native p50 ms | WGPU p99 ms | Native p99 ms |
|---|---|---|---:|---:|---:|---:|
| X11 | AFT | Mailbox | 6.315 | 5.601 | 7.472 | 6.700 |
| X11 | AFT | Mailbox + pressure | 6.323 | 5.124 | 6.990 | 5.965 |
| X11 | AFT | Immediate | 5.594 | 5.042 | 6.698 | 6.019 |
| X11 | AFT | FIFO | 5.603 | 5.066 | 6.780 | 6.094 |
| X11 | Video | Mailbox | 6.319 | 5.874 | 7.313 | 6.865 |
| X11 | Video | Mailbox + pressure | 6.599 | 5.500 | 7.775 | 7.066 |
| X11 | Video | Immediate | 6.087 | 5.395 | 7.132 | 6.670 |
| X11 | Video | FIFO | 5.940 | 5.367 | 7.160 | 7.678 |
| Wayland | AFT | Mailbox | 5.988 | 5.502 | 6.530 | 5.944 |
| Wayland | AFT | Mailbox + pressure | 5.549 | 5.127 | 6.069 | 5.889 |
| Wayland | AFT | Immediate | 5.644 | 5.128 | 6.456 | 5.565 |
| Wayland | AFT | FIFO | 5.879 | 5.826 | 6.790 | 6.079 |
| Wayland | Video | Mailbox | 6.293 | 5.777 | 7.026 | 10.223 |
| Wayland | Video | Mailbox + pressure | 5.857 | 5.349 | 6.449 | 6.526 |
| Wayland | Video | Immediate | 5.794 | 5.407 | 6.606 | 5.911 |
| Wayland | Video | FIFO | 5.868 | 5.833 | 6.294 | 6.059 |

All 16 Linux workload medians are lower, up to 19%; the second
Wayland video mailbox run had a substantial tail regression
(maximum interval 19.430 ms vs 8.100 ms overall; maximum native
draw 19.377 ms, submit 8.679 ms, present 11.944 ms on that run).
This is a CPU-bound virtualized driver with competing host load;
do not imply that native hardware has been validated for this
tail or that the regression has been eliminated. The full build
continues to be the default.

## Complete Windows application and live gameplay

Both optimized application binaries were actually linked from the same
source and local profile. They are independent executables, not a
single dual-backend executable toggled by an environment variable.
The full application is 64,497,664 bytes; the WGPU-free application is
58,924,032 bytes (5,573,632 bytes / 8.64% smaller, excluding PDB).
The two menu-availability unit tests and targeted architecture guards
passed; default, full-preview and WGPU-free root checks passed on
Windows, and full-preview and WGPU-free root checks passed on Linux.

Using the existing isolated checked `--perf-case` Dyscontrolled Galaxy
template, both actual Windows applications ran the same chart, audio
configuration and 1600x900 output at 240 Hz. The runner now accepts a
separate native-only executable and verifies the executable SHA-256,
chart/music/simfile hashes and renderer identity with no environment
opt-in for the WGPU-free application.

```sh
python tools/wgpu-vulkan-reference/compare-live.py <full-exe> <mailbox-case.json> --native-only-binary <native-exe> --frames 2400 --warmup 480
```

Final live results, milliseconds:

| Case | Backend | Frame p50 | p95 | p99 | p99.9 | Max | Draw p99 | >8.334 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Mailbox (2,400 frames) | WGPU | 4.164 | 4.507 | 5.500 | 7.665 | 10.450 | 1.603 | 2 |
| Mailbox (2,400 frames) | WGPU-free native | 4.166 | 4.369 | 4.663 | 6.243 | 8.764 | 0.728 | 1 |
| FIFO (720 frames) | WGPU | 4.170 | 4.319 | 4.389 | 4.590 | 4.590 | 4.022 | 0 |
| FIFO (720 frames) | WGPU-free native | 4.170 | 4.350 | 4.431 | 4.481 | 4.481 | 4.066 | 0 |

All completed live runs had zero unsubmitted IDs, intervals above
16.667 ms, audio underruns, clock fallbacks, or audio timing sanity
failures. Mailbox draw p99 fell 54.6% and frame interval p99 fell
15.2%, at the same capped median. FIFO remained refresh-limited;
the new build's p99 was slightly higher, but the maximum was lower.

Two earlier full WGPU invocations named `deadsync.exe` entered gameplay
and warmed up but did not complete capture within their 180 s / 90 s
limits. The preserved pass-7 executable completed the same 720-frame
FIFO case. A byte-identical copy of the newly built full executable
under the distinct name `deadsync-full-vulkan-reference.exe` then
completed both the FIFO retry and the mailbox comparison above. The
cause of the interrupted captures is not established; they are not
timed samples or evidence of an improvement. The native-only game
completed the FIFO smoke test on its first attempt without the
preview variable. These short runs complement, but do not replace,
the longer pass-7 gameplay measurements and wider device testing.

**Decision:** keep the WGPU-free build as an explicit
option. Its dependency graph, rendered pixels and live execution are
verified, and it improves uncapped renderer costs relative to WGPU.
The full WGPU renderer remains the default until presentation tails
are validated on a wider set of physical GPUs and real displays.
