# OpenGL deadline preview: presentation and host-clock pass

## Scope and baseline

Retain the independent OpenGL preview and its established sprite output.
Investigate the driver presentation tail, with no modifications to the
production DeadSync renderer or audio/judgment clocks. Preserve the initial
preview executable (`target/gl-preview-phase2/baseline.exe`, SHA-256
`CF53C21B6432F446B3713085A8B2B9EB71A2243430C07B7D504B81522C639989`).
Same Windows x64 GTX 1650 SUPER, driver 610.88, nominal 240 Hz display,
release/full LTO, 960x540 / 1,000 sprites / two GPU slots.

Fresh baseline: 4,800 visible 240 Hz frames accepted, zero missed cadence
ticks, draw p50/p99/p99.9/max 0.062/0.303/1.396/3.442 ms; SwapBuffers p99
0.276 ms, max 3.423 ms. Uncapped 1,561 requests/s (draw p99 1.056 ms).
VSync 2,400 frames at ~240/s, draw p99 4.425 ms, max 5.782 ms.

## WGL capability probe

Actual driver advertises `WGL_ARB_create_context_profile`,
`WGL_EXT_swap_control_tear`, `WGL_NV_delay_before_swap`,
`WGL_NV_DX_interop2`, and `WGL_ARB_pixel_format`. It does **not** advertise
`WGL_OML_sync_control`; no real WGL UST/MSC/SBC clock can be claimed.
The default pixel format 9 is accelerated, RGBA8-compatible, depth24,
no alpha bits, exchange swap, and no independent layer swap flag. Explicit
format 17 is copy swap; format 13 is exchange without depth. Core request
3.3 returns a real **GL 3.3 core-profile** context on this machine. All three
alternative choices yielded the exact 2,073,600-byte native RGBA reference.
The probe validates actual advertised extension tokens before use and queries
swap interval. Options are explicit; no new default WGL context policy.

| WGL case | Mode | Draw p50 ms | Draw p99 ms | Draw max ms | Requests/s | Missed cap ticks |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Preserved compatibility | 240 Hz | 0.062 | 0.303 | 3.442 | 240.00 | 0 |
| Core 3.3 | 240 Hz | 0.064 | 0.403 | 4.277 | 239.93 | 1 |
| Copy swap | 240 Hz | 0.063 | 0.665 | 2.733 | 239.46 | 8 |
| Depthless exchange | 240 Hz | 0.062 | 0.367 | 2.890 | 240.00 | 0 |
| Preserved compatibility | Uncapped | 0.587 | 1.056 | 2.421 | 1561 | — |
| Core 3.3 | Uncapped | 0.580 | 1.029 | 2.639 | 1588 | — |
| Copy swap | Uncapped | 0.579 | 1.383 | 2.280 | 1544 | — |
| Depthless exchange | Uncapped | 0.594 | 1.292 | 2.407 | 1503 | — |

Variants are not universal improvements. Depthless also cannot serve the full
DS mesh contract. Existing context and pixel format stay default. Keep the
capability-gated explicit options for investigation of other drivers.

## Late sampling and adaptive VSync

`WGL_NV_delay_before_swap` is a blocking driver wait **before** sampling the
latest scene, rather than rendering early and then blocking for the next
refresh. The scene-to-swap-return metric is an input freshness proxy, not
input-to-photon measurement. 2,400 visible frames, VSync, no host FPS cap:

| Lead | Scene sample to return p50 / p99 ms | Accepted interval p99 / max ms | Request rate |
| --- | ---: | ---: | ---: |
| Normal interval +1 | 4.163 / 4.592 | 4.597 / 6.777 | 240.17 |
| 1.0 ms | 0.613 / 5.056 | 8.374 / 8.945 | 237.66 |
| 1.8 ms | 1.691 / 1.884 | 4.549 / 8.502 | 239.88 |
| 2.5 ms | 2.396 / 2.549 | 4.327 / 8.337 | 239.98 |
| Adaptive interval -1 | 4.161 / 4.563 | 4.564 / 7.302 | 239.97 |

A 1.8–2.5 ms lead can improve scene freshness; too-short lead occasionally
misses an entire refresh. The 2.5 ms lead cut median freshness delay ~42%,
with worse maximum inter-frame spacing in this run. The extension does not
promise a fixed vblank prediction; adaptive mode can tear on late frames.
Both are optional only, not a new stutter-free or default policy.
References: [NV delay-before-swap](https://registry.khronos.org/OpenGL/extensions/NV/WGL_NV_delay_before_swap.txt),
[adaptive swap control](https://registry.khronos.org/OpenGL/extensions/EXT/WGL_EXT_swap_control_tear.txt),
[OML timing](https://registry.khronos.org/OpenGL/extensions/OML/WGL_OML_sync_control.txt).

## Rejected DXGI flip-model interop

The driver advertised D3D11 interop, so an experimental no-Cargo-dependency
D3D11/DXGI host presented frames rendered entirely by GL. It used a hidden
WGL context, a three-image flip-discard swapchain with tearing capability
and optional latency waitable object. A direct registered flip buffer gave
an exact **first** readback but failed the second rotating-buffer capture;
attempting to pre-register all indices produced DXGI_ERROR_INVALID_CALL
(0x887a0001). Direct flip registration was rejected on correctness.

A stable separate shared RGBA8 renderbuffer plus GPU CopyResource passed
full capture/resume/resize checks, including a two-target ring. However,
lock/unlock and cross-API synchronization more than consumed the gains from
DXGI Present. Representative results:

| Path | Cap | Draw p50/p99/max ms | Present p99/max ms | Requests/s |
| --- | --- | ---: | ---: | ---: |
| WGL baseline | 240 | 0.062/0.303/3.442 | 0.276/3.423 | 240 |
| DXGI one target, latency 1, three images | 240 | 0.708/1.065/3.135 | 0.147/0.724 | 240 |
| DXGI two targets, latency 2, three images | 240 | 0.698/0.976/3.252 | 0.135/0.234 | 240 |
| WGL baseline | 0 | 0.587/1.056/2.421 | 0.965/2.385 | 1561 |
| DXGI three targets, latency 2, three images | 0 | 0.631/1.201/3.485 | 0.103/0.266 | 1440 |

The reduction in **Present only** is not an end-to-end victory. Neither one,
two nor three shared targets, one/two latency slots, two/three swap images,
nor bypassing the explicit wait produced an acceptable total result. The
interop implementation was removed from the crate, rather than silently
moving the stalls. Rejected source and benchmark executables/logs are
preserved in ignored `target/gl-preview-phase2/rejected-dxgi-source` and
`target/gl-preview-phase2`. No D3D dependency is retained.
References: [WGL/D3D11 interop](https://registry.khronos.org/OpenGL/extensions/NV/WGL_NV_DX_interop2.txt),
[DXGI flip model](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/dxgi-flip-model).

## DWM clock and phase experiments

The supported global [DWM composition timing API](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmgetcompositiontiminginfo)
can provide a primary-monitor QPC vblank reference, not confirmation of the
application's actual presented frame. The ABI's packed 292-byte layout was
checked against installed Windows SDK `dwmapi.h`. Sample validity checks
reject non-primary monitors, stale/inconsistent timing and invalid QPC
values. A bracketed QPC/Instant bridge measured 100–150 ns uncertainty in
initial probes (does not include DWM timing accuracy). Actual refresh estimate
239.969–239.975 Hz, versus nominal 240. Cadence now supports exact rational
rates in addition to millihertz; no re-anchoring of audio time.

A fixed-phase sweep (2,400 frames each, interval zero) collected the following
host draw and interval metrics. 2.5 ms trial was invalidated by a window
resize/suspension and is deliberately excluded from conclusions.

| Phase after compositor reference | Draw p99 ms | Draw p99.9 ms | Accepted interval p99 ms | Missed ticks |
| --- | ---: | ---: | ---: | ---: |
| Free 240 Hz | 0.311 | 1.158 | 4.483 | 0 |
| 0 | 0.244 | 1.208 | 4.369 | 0 |
| 0.5 ms | 0.373 | 1.505 | 5.156 | 3 |
| 1.0 ms | 0.265 | 0.692 | 4.477 | 0 |
| 1.5 ms | 0.274 | 1.260 | 4.456 | 0 |
| 2.0 ms | 0.317 | 1.112 | 4.555 | 0 |
| 3.0 ms | 1.143 | 2.831 | 5.251 | 0 |
| 3.5 ms | 0.405 | 1.332 | 4.531 | 0 |

Several phases improve individual metrics, but results vary. End-of-run
phase error without resampling was about 100–140 us over 10 seconds.
Optional resampling only in available slack slews at most 50 us per sample,
rejects implausible clock changes, and reports corrections/deferred samples.
It is not used by default and does not change the game clock. More than one
refresh can be missed by OS/driver scheduling even with calibrated phase.

Two 4,800-frame re-sampled phase runs (0 and 1.0 ms) applied all 39 allowed
50-us-bounded updates; maximum sampled query costs 23.3/23.7 us after the
initial ~1.5 ms probe. Final signed phase corrections were +7.2/-2.7 us,
showing the rational schedule can track the reference. The actual draw p99
was 1.153/1.052 ms with 16/12 missed host ticks, respectively. The observed
worst interval exceeded 41 ms. **A tighter clock fit did not translate to
better frame pacing in these runs.** Phase alignment remains a diagnostic
mode only, not the default release policy.

## Reusable high-resolution timer

Rust 1.100's Windows `thread::sleep` implementation creates and closes a high-
resolution waitable timer each call. The optional `FrameWaiter` uses a retained
unnamed auto-reset timer, rearming it before each coarse deadline and spinning
only the remaining margin, falling back on unsupported OS versions or error.
No global timer setting or thread priority is changed. See Microsoft's
[high-resolution waitable timer documentation](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-createwaitabletimerexw).

Visible 240 Hz, interleaved 4,800-frame runs, same 800-us fine-spin margin:

| Wait mode | Draw p99 ms | Interval p99 ms | Wake lateness p99 us | Missed ticks |
| --- | ---: | ---: | ---: | ---: |
| Standard A | 0.336 | 4.417 | 15.77 | 1 |
| Reusable A | 0.350 | 4.432 | 14.17 | 0 |
| Reusable B | 0.381 | 4.911 | 15.47 | 4 |
| Standard B | 0.391 | 4.632 | 29.20 | 1 |

All accepted 4,800 requests, zero Rust allocations and timer failures.
GPU/WSI tails remain noisy and there is no repeatable end-to-end winner.

The isolated host benchmark (no window or GPU, 8,000 deadlines at 1,000 Hz,
zero spin margin, ABBA ordering) measures Windows thread CPU accounting:

| Mode | Thread kernel ms | Thread user ms | Missed ticks | Wake p99 us |
| --- | ---: | ---: | ---: | ---: |
| Standard A | 140.625 | 78.125 | 66 | 973.2 |
| Reusable A | 15.625 | 62.500 | 30 | 860.4 |
| Reusable B | 46.875 | 31.250 | 22 | 788.0 |
| Standard B | 218.750 | 46.875 | 62 | 980.0 |

Mean measured pacing-thread CPU time decreased from 242.19 to 78.13 ms
(~68% less); missed ticks fell from 128 to 52 across the two runs. The CPU
accounting granularity and OS scheduling variability are reflected in the
individual measurements. This is a genuine improvement to isolated waiting
cost. Retain the reusable waiter as an opt-in in the preview; it does not
prove elimination of driver stalls. The existing DeadSync Win32 event loop
already has its own high-resolution waitable timer, so integration should
reuse that ownership instead of adding another competing pacing thread.

## Verification and decision

13 deterministic tests passed, including exact rational rates, bounded fence
waiting, capability token parsing, format selection, phase arithmetic and
waiter behavior. Clippy `--all-targets -- -D warnings` and compile checks for
i686 Windows, x86_64 Linux, arm64 macOS passed. Final real GL 3.3 core context
with explicit SubData passed all GPU capture/lifetime/resize checks, 120/120
accepted and zero allocations. Cargo dependency tree still lists only the
preview crate. Preserve standard WGL defaults; new capabilities, phase and
waiter remain opt-in for feedback, because no tested alternative established
a repeatable full visible-frame tail reduction. Keep the existing native
backend unchanged. All raw logs and preserved comparison executables live
under ignored `target/gl-preview-phase2`.
