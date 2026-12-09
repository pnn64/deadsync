# DirectX deadline preview: full ordered scene

Date: 2026-12-09. This is the second standalone pass, not an application
backend replacement. See [first-pass report](2026-12-09-directx-deadline-preview.md)
for the compact sprite, presentation, timer and retirement experiments.

## Contract and design

The current DirectX alias in Deadsync resolves to native OpenGL. Use that
unchanged renderer as the baseline, not the removed wgpu implementation.
The main objectives are accepted frame throughput and high-percentile
frame work/presentation latency, with correct rendered output and no
normal-frame Rust allocations. The median is measured too, rather than
silently ignoring a trade-off. No runtime crates, compile-time crates,
build script, window crate, scene crate, or runtime shader compilation
are needed by the preview.

The second path reuses the first path's device, surface, presentation
policies, latency-one admission and event-query retirement. It supports
the real 100-byte sprite, 24-byte colored vertex, 60-byte textured vertex
and 184-byte textured instance layouts, with exact compile-time layout
checks at the external producer boundary. The host borrows the main
streams directly when there is no attachment graph; otherwise it
flattens the graph into reusable storage and counts that work in the
preview timing. The API validates ranges, texture generations, target
feedback, and capacities, before accepting frame work.

The renderer creates shaders, input layouts, blend/depth/sampler states
and stream buffers outside ordinary warm rendering. It retains immutable
geometry, streams each shared vertex/instance array once per GPU slot,
and caches actual state bindings while preserving painter order.
D3D11.1 constant-buffer ranges reserve 256 bytes per 64-byte matrix and
upload successive camera pages once; older runtimes use small 64-byte
constant buffers, creating additional buffers only at a new high-water
mark. Reusable RGBA/R8 textures receive borrowed byte updates, and
mipped RGBA textures regenerate their chain on update.

Lua AFT passes have explicit render-target/SRV transition handling,
RGBA8 or RGBA16F color, optional D16 depth, independent alpha policy,
viewport and preserve semantics, and defined zero initial contents for
forward references. The main target clears to opaque alpha and masks
alpha writes, matching native GL. D3D coordinates require no extra
offscreen Y flip; CCW fronts correspond to the native GL winding.
The material sampler follows native GL's persistent per-image sampler
state for an additive image, including when it aliases the primary.
This deliberately preserves the legacy DirectX alias behavior instead
of giving the additive stage a new independent default repeat policy.

## Real-device image gates

Same unchanged producer fixtures and actual textures, native GL hidden
window vs true D3D offscreen target, 96x96 RGBA8 captures. The final
Shader Model 4 indexed path was tested both on the default feature
level with camera ranges and forced FL10.0 with small camera buffers.
Results were identical between these two D3D configurations:

| Suite | Captures | Exact frames | Exact channels | Delta 1 | Delta 2 | Larger |
|---|---:|---:|---:|---:|---:|---:|
| Rotated/offset/faded sprite, video, meshes, updates | 168 | 76 | 6,170,022 | 23,124 | 6 | 0 |
| Full materials, depth, retained/transient mesh, UV overrides, winding | 168 | 88 | 6,186,592 | 6,468 | 92 | 0 |
| Lua AFT attachment formats, alpha/depth, preservation, ordering and resize | 540 | 540 | 19,906,560 | 0 | 0 | 0 |

In total, 704/876 images and 32,263,174/32,292,864 channels were exact
(99.908%). Alpha was exact everywhere. Main-scene cross-API rounding
differences are explicitly bounded at two 8-bit channel values; no
claim is made that different APIs rasterize and round to identical
RGB bytes. The AFT gate is exact. The capture comparison script checks
all bytes and fails on a missing/extra image, wrong size, unexpected
alpha or any delta exceeding these gates. GL does not implement mips
in this baseline, so a separate D3D real-device test checks a known
8x8-to-1 average, base-level sampling, mip regeneration, both camera
buffer paths including a page boundary, and successive YUV updates.
Other real-device tests check stale generations, invalid updates, no
update on suspension, forward target initialization, preserved state,
retained capacity, feedback rejection, and resize.

## Measurement

Same machine as the initial pass: Xeon E5-2696 v4, GTX 1650 SUPER
(driver 610.88), Windows 11 build 26100, ~239 Hz desktop. Release
optimized fat-LTO comparison executable SHA-256:
ca9764d2e11583df8b790263f1fbcbd6659609d4bd5e0685c221e136e9d17617.
960x540 real visible window, no VSync, 240 warmup frames at 240 Hz.
Both use the same exact absolute cadence and reusable high-resolution
host wait, 500 us spin window, 2 ms submission deadline. In the native
timing include texture update plus draw/present; in preview also
include the scratch host's scene conversion. No readback or GPU timing
queries during measurement. Update RGBA and 640x360 YUV420 on 75% of
frames. Workload: 1,025 sprites in 73 draw ops including colored
triangles; full workload: 1,026 sprites, 82 main ops, four textured
instances and three Lua targets (98 extra ops).

Initial capped runs (2,400 attempts each), milliseconds:

| Scene/rate | Backend | Accepted | Work p50 | Work p99 | Work p99.9 | Accepted interval p99 |
|---|---|---:|---:|---:|---:|---:|
| Mixed 240 | GL | 2400 | 0.121 | 0.389 | 1.104 | 4.548 |
| Mixed 240 | D3D11 | 2400 | 0.167 | 0.251 | 0.286 | 4.371 |
| Full 240 | GL | 2400 | 0.146 | 0.408 | 0.841 | 4.617 |
| Full 240 | D3D11 | 2400 | 0.205 | 0.290 | 0.409 | 4.485 |
| Full 480 | GL | 2400 | 0.143 | 0.416 | 1.259 | 2.531 |
| Full 480 | D3D11 | 2400 | 0.184 | 0.281 | 0.336 | 2.398 |

Uncapped, 6,000 attempts:

| Backend | Full scene accepted | Accepted submissions/s | Work p50 | Work p99 | Work p99.9 |
|---|---:|---:|---:|---:|---:|
| GL | 6000 | 760.79 | 1.292 | 1.770 | 2.463 |
| D3D11 | 5999 | 1435.31 | 0.683 | 1.015 | 1.596 |

The first run therefore showed ~89% more accepted submissions per
second and materially lower p99/p99.9 frame work. The preview's
capped median is **higher**, by about 41–60 us. This is not an
across-every-metric speedup, and scheduling outliers remain in accepted
intervals despite improved work tails. All capped attempts in the
initial runs were accepted, although the 480 Hz absolute cadence
missed two ticks on GL and one on D3D. The lone uncapped D3D defer was
counted rather than misrepresented as a completed frame. Both had zero
warm Rust allocations and reallocations. A submitted Present is not
a physical scanout measurement.

Reverse-order repeat (2,400 attempts at 240 Hz, 4,800 at 480 Hz;
6,000 uncapped). All attempts were accepted on both paths.

| Scene/rate | GL work p50 / p99 / p99.9 (ms) | D3D work p50 / p99 / p99.9 (ms) |
|---|---:|---:|
| Mixed 240 | 0.127 / 0.390 / 1.351 | 0.160 / 0.242 / 0.294 |
| Full 240 | 0.154 / 0.435 / 1.297 | 0.195 / 0.305 / 0.360 |
| Full 480 | 0.143 / 0.442 / 1.188 | 0.188 / 0.290 / 0.422 |
| Mixed uncapped | 0.812 / 1.268 / 2.057 | 0.474 / 0.696 / 1.603 |
| Full uncapped | 1.266 / 1.798 / 2.671 | 0.676 / 0.943 / 1.538 |

Mixed uncapped throughput increased from 1201.03 to 2047.67
submissions/s (+70.5%); full from 773.85 to 1448.65 (+87.2%).
Full 480 Hz accepted-interval p99 went from 2.519 to 2.393 ms.
Neither renderer missed a frame admission in that run, but both
missed four absolute schedule ticks. Such host scheduling outliers
are not eliminated by a faster rendering path. The repeated mixed
240 Hz run had one D3D missed tick and a worse maximum interval
(8.29 vs 6.98 ms); the full 240 Hz run instead favored D3D
(5.34 vs 9.44 ms). This is why the results do not establish
stutter-free operation, despite consistent frame-work tail gains.
## Measured defaults

Full scene, 1,800 attempts at 480 Hz each, all 1,800 accepted.
Work percentiles in ms:

| Camera / upload / geometry / slots | p50 | p99 | p99.9 |
|---|---:|---:|---:|
| Offset / discard / indexed / 2 | 0.1852 | 0.2811 | 0.5143 |
| Small / discard / indexed / 2 | 0.1930 | 0.3049 | 0.5353 |
| Offset / no-overwrite / indexed / 2 | 0.1901 | 0.2794 | 0.3527 |
| Offset / update / indexed / 2 | 0.2017 | 0.3247 | 0.6060 |
| Offset / discard / strip / 2 | 0.1984 | 0.2963 | 0.5701 |
| Offset / discard / indexed / 3 | 0.1905 | 0.2899 | 0.5162 |

Retain capability-selected ranges, discard and indexed geometry with
two slots: no alternative demonstrated a clear overall improvement
across median and tails. No-overwrite is a useful diagnostic, but the
similar p99 and variable p99.9 do not justify changing the default.
Only actual retired slots may be reused; no hidden queue or global
idle wait was introduced.

## Verification and limits

Strict all-target Clippy, seven portable unit tests, four explicit
real-GPU tests (two compact and two full scene), forced FL10.0 with
the full fixture matrix, x86 and ARM64 Windows compile checks, Linux
compile check, dependency tree and repository architecture guard passed.
The compact path remains independently tested: paired runs against the preserved first-pass executable (12,000 frames, 1,000 sprites) measured 2,954-2,974 vs 2,961-2,983 accepted submissions/s, with all frames accepted, unchanged upload/record cost within run-to-run variation, and zero warm Rust allocations. Reproduction commands
are in the crate README. Raw local measurements and captures live
under target/directx-scene-ab; the script can regenerate them.

The crate remains standalone, and neither the old aliases nor the
game's render facade is changed. Integration and measurements across
other GPUs/drivers, Windows versions, fullscreen modes, video streams
and long play sessions remain separate gates. No API can guarantee
that the scheduler, driver, GPU or desktop compositor never stalls.
