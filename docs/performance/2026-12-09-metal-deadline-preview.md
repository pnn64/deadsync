# Metal deadline preview — initial independent renderer

## Objective / baseline

Priority: frame deadlines and low tail latency for a rhythm game, then
throughput; no dropped quality or changed painter order. This standalone first
pass is a sprite renderer, not a replacement for the full native Metal
backend. The existing app has not been switched to it.

Native reference: `eb071863209e04b8c0e4a273d7b42c57edfaca88`, exact source
export prior to implementation. Actual native Metal and new renderer through
the same window/event-loop host, 960x540 physical-pixel visible window, 1,000
animated 100-byte instances, one 64x64 patterned RGBA atlas, linear clamp,
one or 32 ordered sprite runs, 5 blend modes, constant or per-run cameras.
Native no-pressure Immediate (unless VSync specified); same scene generation,
no approximate output. Benchmark rate includes generation, bridge conversion,
rendering and event-loop work. Draw timing includes the bridge and all
renderer stages. Allocations count Rust allocation and reallocation calls,
not opaque OS/driver allocations. Accepted means submitted, not scanned out.

Machine: MacBookAir6,1, Intel Core i5-4260U (1.40 GHz), Intel HD Graphics 5000,
4 GiB RAM, macOS 11.7.11 build 20G1443, x86_64, 1366x768 nominal 60 Hz display.
Rust 1.100.0 (0ef1bc386), release opt-level 3, full LTO, no debug assertions,
no overflow checks, panic abort for both. Tested via SSH on the console
user's WindowServer with temporary caffeinate assertions; no competing build
during timing. No physical scanout measurement or Apple Silicon runtime data.

Preserved baseline binary SHA-256:
`81dfe5cadaa44adc3141f30c7c0e92d2f204f9ccbdebcc3a517649690a1993ed`.
First A/B candidate:
`e6847c028bf5828f1b169091f5a1d45b7be43dc729052bd3760dc069e7b50935`.
Final shared A/B executable (unchanged native code, staged cadence selectable):
`a0f4f9067e8f40e63d19e87a9e5057473dbaa14b7a72ad5c52de883a89014527`.

## Architecture

Direct Objective-C runtime and Metal/QuartzCore/AppKit system ABI, with no
Cargo dependencies/build script. One command buffer per frame, one pass for
sprites, no depth target. Precompiled five blend pipelines, immutable private
atlas via one upload blit, mapped pre-touched shared instance stores, cached
selectors and run bindings. Two upload slots independent of three drawables.
GPU command completion guards reuse; failure poisons the stream, busy slot
returns explicit Deferred at a deadline without overwriting its data.
Acquire a drawable only when the slot is free and uploaded. Framebuffer-only
layer as ordinary path; opt-in screenshot blit with actual texture extent and
BGRA-to-RGBA conversion. Offscreen explicit resize drains previous work and
allocates replacement resources transactionally. All timing is host-monotonic;
GPU duration samples optional, not presentation timestamps.

The design follows the Metal best practices for
[command buffers](https://developer.apple.com/library/archive/documentation/3DDrawing/Conceptual/MTLBestPracticesGuide/CommandBuffers.html)
and [buffering](https://developer.apple.com/library/archive/documentation/3DDrawing/Conceptual/MTLBestPracticesGuide/TripleBuffering.html).
Apple's [nextDrawable documentation](https://developer.apple.com/documentation/quartzcore/cametallayer/nextdrawable%28%29?changes=_2_2&language=objc)
is why the slot deadline cannot be advertised as a hard WSI/runtime bound.
A driver call, OS scheduling or display compositor can still stall.

## Correctness and isolation

30 native readbacks at 96x96, counts 0/1/7/37/128, 1/5/11 runs, two phases,
all blends, rotations, local offsets, UV transforms beyond the texture bounds,
edge fade and texture masks, camera/fallback: both indexed and non-indexed
preview paths matched **all 276,480 pixels, 1,105,920 RGBA bytes**, max channel
delta zero. The same native image comparison is reproducible with
tools/compare_native.py. Standalone in-memory Metal smoke and actual direct
AppKit window smoke passed ordered overlap, RGBA readback, suspend, resize
(offscreen restoration), invalid instance bounds. There were zero Rust
allocations/reallocations during warm and timed renderer calls in the A/B
runs. A/B bridge checks all offsets and size/alignment before sharing the
native instance slice. Seven deterministic tests, x64/arm64 macOS compile
and strict Clippy checks, dependency tree and architecture test pass.
This does not test full scene meshes, render targets, video, dynamic textures
or scanout.

## Initial geometry and slot selection

120 warmup iterations; 600–1,200 sampled requests at each rate. Initial
scheduler used a conventional sleep and final 600 us spin for both paths.
Timed draw duration (microseconds), not display intervals.

| 240 Hz / 1,000 sprites | Runs | Slot count | p50 | p99 | Max | Missed ticks / deferred |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Native 1 | 1 | 3 | 257.36 | 845.86 | 38506.10 | 18 / 0 |
| Preview indexed | 1 | 2 | 232.32 | 321.18 | 650.45 | 0 / 0 |
| Preview nonindexed | 1 | 2 | 230.97 | 316.84 | 461.49 | 0 / 0 |
| Preview nonindexed | 1 | 1 | 273.14 | 359.48 | 514.47 | 0 / 0 |
| Preview nonindexed | 1 | 3 | 227.52 | 295.58 | 396.44 | 0 / 0 |
| Native 2 | 1 | 3 | 251.68 | 283.25 | 433.76 | 0 / 0 |
| Native | 32 | 3 | 286.29 | 354.89 | 1949.20 | 0 / 0 |
| Preview indexed | 32 | 2 | 265.84 | 349.64 | 481.66 | 0 / 0 |
| Preview nonindexed | 32 | 2 | 262.70 | 330.58 | 531.58 | 0 / 0 |

Three slots performed similarly to two at 240 Hz; two caps queue depth with
less upload storage. One slot has less overlap and materially higher median.
Non-indexed avoids index-fetch overhead on this integrated GPU, wins median
in both capped draw cases; measured tails vary. Indexed remains selectable.
Native 1 had a rare long acquisition stall. Native 2 demonstrates normal
run-to-run variation; do not infer a consistent 38 ms advantage from one
spike.

Initial 60 Hz no-pressure: native 328.39 us p50 / 445.23 us p99,
preview nonindexed 306.10 / 393.33; 120 Hz native 330.43 / 397.27,
preview 341.29 / 437.49 (small regression in that run). VSync at 60 Hz:
native 323.64 / 399.33, preview 304.29 / 381.82. All accepted requests in
these capped runs.

Uncapped was not a reliable timing policy. Native single-run rates 135 and
152 requests/s, preview nonindexed 211 (1,183 of 1,200 attempts accepted).
Native had drawable acquisition near 1.007 s; preview accepted intervals
also occasionally exceeded a second because command completion stalled.
The benchmark's deliberately generous 250 ms reuse deadline explains
preview draw tails around 250 ms. Multi-run uncapped rates varied even
more (native 99, indexed preview 176, nonindexed preview 114). Do not count
deferrals as rendered frames; do not choose uncapped solely for FPS.
This exposed a WSI/over-submission bottleneck rather than evidence that
unlimited rendering is smooth. Prefer a validated absolute cadence.

## Absolute cadence: macOS timer coalescing

Using a single OS sleep followed by a 600 us spin was up to ~3.6 ms late at
60 Hz, even with perfectly computed absolute ticks. Single mach_wait_until
alone was similarly coalesced. The retained staged wait reserves a third of
the remaining time for a second shorter OS wait (possibly repeated), then
spins near the absolute deadline. This avoids an aggressive process-wide
QoS change or full-period spinning. Independent timer measurements, same
600 us configured spin, 1,200 requests at 120/240 Hz, 600 at 60 Hz:

| Timer | Hz | p50 late (us) | p99 late (us) | Max late (us) | Missed |
| --- | ---: | ---: | ---: | ---: | ---: |
| std sleep | 240 | 350.69 | 437.98 | 514.00 | 0 |
| staged Mach | 240 | 0.19 | 0.33 | 61.29 | 0 |
| std sleep | 60 | 2850.10 | 3553.23 | 3597.86 | 0 |
| staged Mach | 60 | 0.19 | 0.46 | 69.64 | 0 |
| staged Mach | 120 | 0.19 | 0.26 | 6.84 | 0 |

These are host wake-up lateness, not game or physical presentation latency.
No change to the audio clock, system timer resolution or thread priority.

## Final paced visible A/B

Same staged scheduler for both backends, warmed at the actual rate. 3,600
sampled requests per 240 Hz case, 1,200 at 480 Hz, 600 at 60/120 Hz. Every
request submitted; zero missed cadence ticks and zero draws above the
requested period in these measured runs. All measurements below are
microseconds; request rates are not display refresh.

| Case | Native p50 / p99 | Preview p50 / p99 | Native max | Preview max | Preview requests/s |
| --- | ---: | ---: | ---: | ---: | ---: |
| 240 Hz, 1 run | 253.09 / 323.71 | 270.75 / 288.83 | 559.56 | 875.40 | 239.93 |
| 240 Hz, 32 runs | 290.30 / 346.08 | 266.73 / 289.56 | 735.07 | 424.91 | 239.93 |
| 480 Hz, 1 run | 172.37 / 285.03 | 155.68 / 257.74 | 1120.00 | 746.01 | 479.45 |
| 120 Hz, 1 run | 257.89 / 297.96 | 269.31 / 322.88 | 398.65 | 384.42 | 119.90 |
| 60 Hz VSync, 1 run | 201.65 / 286.92 | 254.47 / 308.32 | 369.55 | 405.44 | 59.98 |

32-run 240 Hz p99 improvement 16.3%, median 8.1%; 480 Hz median 9.7%,
p99 9.6%. The final single-run 240 Hz median, and 120/60 Hz medians in
that series, were slower: earlier 240/60 measurements favored the
preview, so these are mixed results, not proof of universal improvement.
CPU frequency/power and the presentation path vary across runs; no
isolated CPU frequency-control experiment was performed.

A repeat in reverse order at each rate was also fully accepted, with zero
missed ticks. Native vs preview p50/p99 (us): 60 Hz VSync 253.00/293.71 vs
234.99/271.47; 120 Hz 258.09/276.70 vs 275.36/296.02; 240 Hz one run
256.30/360.42 vs 271.12/285.94. The 240 Hz median is ~6% higher in these
final runs but p99 ~11–21% lower; the 120 Hz regression is repeatable.
Changing the default backend is premature.
The independent dependency-free AppKit demo (no native backend/window
wrapper, same Mac) warmed 120 submissions, then submitted 2,400/2,400 at
240 Hz over 10.001 s with zero missed ticks and no deferrals. CPU draw
p50 240.60 us, p99 280.29 us, max 361.23 us; retired GPU time p50 806.28 us,
p99 898.68 us, max 3,926.14 us. Driver GPU timestamps and host submission
times do not prove pixels reached the panel at those rates. Final native
pixel comparison remained exact, and repeated offscreen and direct-AppKit
smoke passed.

A queue-capacity experiment retained the same two upload slots but raised the
driver's maximum command-buffer count from two to three. At 240 Hz (single
run), p50/p99 were 235.00/275.25 us vs 233.44/302.32 for the original;
at 120 Hz 234.19/333.37 vs 236.62/346.67. Differences and maxima were mixed
against the immediately adjacent original runs (and within observed
cross-run variability). The larger driver queue did not earn default status;
the tested two-slot implementation remains.
**Decision:** retain the isolated first-pass preview, not replace native
Metal yet. The staged cadence substantially improves host wake-up timing
and the bounded resource strategy gives good high-rate headroom on this
old GPU. The measured 60/120 Hz variation, occasional uncapped WSI stalls,
Apple Silicon/other-driver behavior, and full-scene parity remain acceptance
gates. Next work should be multi-texture/resident resource ownership, mesh
and offscreen passes, presentation timestamps/feedback and back-pressure
isolation, followed by the same A/B test through the actual full renderer.
Never change song timing to compensate for a missed render tick.

## Reproduction

See the crate README for exact commands; the A/B host builds in a separate
scratch workspace so its reference dependencies cannot enter the preview.
Set DEADLIB_METAL_STAGED_PACE=1 for the final shared-scheduler comparisons.
The original native baseline executable and logs remain in the isolated
remote scratch directory. Both the initial and final runs use the native
three-frame baseline even though the host's slots argument configures only
the preview. Raw logs copied to the ignored local target/metal-preview-ab
directory.
