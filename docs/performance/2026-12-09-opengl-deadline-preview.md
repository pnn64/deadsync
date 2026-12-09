# OpenGL deadline preview — initial independent renderer

## Objective / reference

Create the first dependency-free OpenGL preview, prioritizing 240 Hz deadline
headroom and bounded GPU work over unlimited CPU submission. Leave production
OpenGL untouched. The first contract is an axis-aligned, RGBA, alpha-blended
sprite workload: 1,000 animated quads, one atlas, identical painter order,
960x540 drawable, nearest sampling. It is not the entire production scene API.

Baseline: `c2936e109d0be5cb34ab9c85be59fe13cd810e80` (native OpenGL), captured
before renderer implementation. Windows x64, Intel Xeon-family 44 logical
cores, GTX 1650 SUPER, driver 610.88, OpenGL 4.6 compatibility context, nominal
240 Hz display. Rust 1.100.0 (0ef1bc386), release, full LTO, same target flags.
Initial preserved native comparison executable SHA-256:
`0456A905DD8820B8F4A53F57CAB14443B5337208881AD8E869D3B3EE051C4DFD`.
No competing builds or benchmark processes during the timed runs.

The existing app uses presentation pressure for Mailbox with VSync disabled;
on native OpenGL that adds a full `glFinish` after SwapBuffers. Immediate
omits it. The comparison measures both policies; the preview's bounded slot
policy never uses that per-frame finish. Do not interpret the native-pressure
comparison as a same-policy (unbounded) throughput improvement.

## Implementation

Direct WGL and a typed minimal GL dispatch table, zero Cargo dependencies.
A single immutable atlas/program/quad index buffer, a compact 48-byte sprite
layout, pre-built per-slot VAOs, 1–3 separate upload stores. A GPU fence guards
each slot, no overwrite before signaling; a timed-out wait leaves the slot
and ring unchanged and reports `Deferred`. Coherent persistent mapping is
optional, with fixed-store SubData for GL 3.3 hardware. Explicit transient
mapping/orphaning alternatives make it possible to measure rather than assume
modern API speed. Common render state is configured once. No depth clear or
non-sprite shader features in this narrow benchmark. Rational absolute host
cadence, optional non-blocking GPU query retirement and trace recording do not
modify song or audio time. All drivers can still block GL/WSI calls.

## Pixel and lifetime checks

All four streaming modes produced the exact 2,073,600 RGBA bytes of the
preserved native 960x540 reference for 1,000 sprites:
`E51E70F23F0B889E2C7148D33059EC5431B06F8D004575E959A59E66AA109551`.
Real GPU capture checks passed for all four modes: UV orientation, texture
sampling, alpha painter order, empty frames, alternating variable counts across
slot reuse, capacity rejection, suspend/resume and window resize. GPU queries
were exercised on each path. No Rust allocations or reallocations in measured
12-frame capture-test runs (captures themselves took place before measurement).
Seven deterministic tests passed (including mocked fence ready, timeout,
flush and failure paths); Clippy all targets with `-D warnings`,
compile checks on i686 Windows, x86_64 Linux and arm64 macOS, architecture
boundary check, and dependency tree (crate only) passed. Non-Windows checks
exercise the shared renderer, not unimplemented platform context factories.

## Streaming and slot sweep (hidden window)

2,400 measured frames per configuration, 120 warmup iterations. Same scene,
CPU render duration excludes native instance-format conversion; rate includes
scene generation and conversion. Hidden window does not test physical scanout.

| Upload mode | Slots | Uncapped accepted requests/s | Draw p99 (ms) | Draw max (ms) |
| --- | ---: | ---: | ---: | ---: |
| Persistent | 1 | 924 | 1.880 | 6.299 |
| Persistent | 2 | 1065 | 1.530 | 3.961 |
| Persistent | 3 | 969 | 1.773 | 11.519 |
| SubData | 1 | 883 | 2.333 | 4.037 |
| SubData | 2 | 1133 | 1.306 | 2.346 |
| SubData | 3 | 1035 | 1.717 | 2.813 |
| Mapped | 1 | 877 | 1.940 | 3.346 |
| Mapped | 2 | 1001 | 1.641 | 3.170 |
| Mapped | 3 | 923 | 2.146 | 6.827 |
| Orphan | 1 | 885 | 2.066 | 3.381 |
| Orphan | 2 | 862 | 2.184 | 5.337 |
| Orphan | 3 | 1030 | 1.575 | 3.638 |

2-slot capped 240 Hz comparison:

| Mode | Median draw (ms) | p99 (ms) | Max (ms) | Missed cadence ticks |
| --- | ---: | ---: | ---: | ---: |
| Native pressure | 0.843 | 1.755 | 4.407 | 6 |
| Native no-pressure | 0.068 | 1.195 | 5.411 | 1 |
| Persistent | 0.063 | 0.637 | 2.351 | 0 |
| SubData | 0.063 | 0.462 | 3.863 | 0 |
| Mapped | 0.141 | 1.648 | 7.919 | 2 |
| Orphan | 0.079 | 0.913 | 9.965 | 5 |

Two slots offered the most reliable overlap for the important persistent and
SubData paths. The map/unmap and orphan strategies did not earn default status.

## Visible-window A/B, repeated in different order

Actual native Windows event loop, uncapped swap interval zero, absolute host
cadence of 240 Hz, 4,800 measured attempts per run after warmup. Each run
accepted all 4,800 submissions. p50/p99/p99.9/max are **draw duration**, not
physical-display interval. Measurements are milliseconds.

| Case | Run | p50 | p99 | p99.9 | max | Missed ticks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Native pressure | 1 | 0.622 | 1.752 | 3.220 | 4.133 | 2 |
| Preview persistent | 1 | 0.066 | 0.550 | 2.201 | 3.302 | 0 |
| Preview SubData | 1 | 0.079 | 0.512 | 1.788 | 2.108 | 0 |
| Native no-pressure | 1 | 0.065 | 0.574 | 1.715 | 2.142 | 0 |
| Native pressure | 2 | 0.533 | 1.178 | 1.962 | 3.487 | 4 |
| Preview persistent | 2 | 0.062 | 0.322 | 1.203 | 1.817 | 1 |
| Preview SubData | 2 | 0.069 | 0.562 | 2.078 | 3.873 | 0 |
| Native no-pressure | 2 | 0.065 | 0.450 | 1.716 | 1.938 | 0 |

Against native pressure, persistent cuts median draw by 88–89% and p99 by
69–73%. Against native no-pressure the capped median is within roughly the
same range; the tails vary, not an across-the-board improvement. A missed
host tick can still occur due to scheduling even when draw time is well
within budget. The repeated visible run found persistent better in p99.9 and
maximum; SubData also performs well, including on the separate GL 3.3
compatible code path. Retain persistent as Auto when available, two slots;
SubData when storage support is absent. All four remain explicitly selectable.

Uncapped actual visible window (4,800 accepted requests each):

| Case | Requests/s | Median draw (ms) | p99 (ms) | p99.9 (ms) | Max (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Native pressure | 1433 | 0.568 | 1.270 | 2.967 | 3.875 |
| Preview persistent | 1495 | 0.599 | 1.163 | 1.539 | 2.860 |
| Preview SubData | 1543 | 0.592 | 1.129 | 1.901 | 2.811 |
| Native no-pressure | 1675 | 0.532 | 0.972 | 1.626 | 2.633 |

Preview improves throughput and several tail metrics versus native pressure,
but **native no-pressure is faster uncapped** (persistent preview is ~11%
slower by requests/s). The preview deliberately limits GPU work; this and
feature differences preclude a universal performance claim. Keep it separate
from production. For a rhythm game, the capped deadline results are the
primary evidence for continuing the experiment, not proof of stutter-free
physical presentation or readiness to replace the complete backend.

## Longer standalone visible run

Default persistent, two slots, immediate swap, 12,000 attempts at 240 Hz:
12,000 accepted, no deferred frames, zero missed cadence ticks, zero draw
calls exceeding the 4.167 ms period, zero Rust allocations/reallocations.
Draw p50/p99/p99.9/max = 0.062/0.289/1.331/3.613 ms; the **accepted interval**
p99/max = 4.386/7.724 ms. Swap p99/max = 0.267/3.589 ms, demonstrating that
WSI remains the tail bottleneck. These are host measurements, not scanout.
A stress run with 50,000 sprites, one slot and zero requested wait accepted
all 240 draws, but driver fence polling itself took up to 1.600 ms: even a
zero GL timeout is not a hard maximum for the wall-clock call. Mocked fence
status tests exercise the deferred branch deterministically.

VSync mode with GPU queries accepted 1,200 swaps at ~240/s; median GPU span
32.48 us, p99 34.85 us, but swap-call maximum 12.265 ms. This is evidence
against claiming zero display stutters just because GPU work is very fast.

## Reproduce

See the [crate README](../../crates/deadlib-render-backend-gl-preview/README.md)
for the dependency-free demo, A/B build command, settings and trace format.
The baseline, RGBA samples and raw benchmark logs live under the ignored
`target/gl-preview-ab` scratch directory. Shader/source are checked in; only
system OpenGL and native window APIs are required at runtime.
