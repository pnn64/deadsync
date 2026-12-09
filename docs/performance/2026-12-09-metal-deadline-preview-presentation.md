# Metal deadline preview — bounded presentation handoff

## Contract and baseline

Third pass: isolate the potentially blocking CAMetalLayer drawable acquisition
from the scene/render owner. Do not queue scenes or change song time; do not
hide a deferred request as a displayed frame. Keep the previous directly
acquired renderer as an exact comparison and conservative default until
the live application can exercise the worker preflight and display timing.

The implementation is still the isolated, zero-Cargo-dependency preview.
Same MacBookAir6,1, i5-4260U, Intel HD Graphics 5000, macOS 11.7.11 (20G1443),
4 GiB RAM, x86-64, Rust 1.100.0, release opt-level 3, full LTO, same actual
visible-window A/B and source snapshot as previous scene pass. Baseline
scene SHA-256:
`84af004c404f370cb2c064bfe80529ffba4cf147c53827e04480d3509828a56a`.
Compact baseline SHA-256:
`0762efa1ccb55cfa2e94b0525fb7e20f5e95e1551c097688c73fb87a54d40cab`.
No competing benchmark or compilation during measured intervals.

A fresh preserved direct scene run at 240 Hz, 2,400 mixed/graph requests,
accepted all, zero misses, p99 draw 0.5058 / 1.2859 ms (graph budget 2.8 ms).
The same direct renderer uncapped mixed scene had acquisition p99
208.0617 ms and max 744.3427 ms; draw p99 208.6432 ms/max 745.0125 ms.
Thus hundreds of milliseconds of render-thread stalls were actually
observed in nextDrawable on this driver, not inferred from GPU timings.

Apple documents that [nextDrawable](https://developer.apple.com/documentation/quartzcore/cametallayer/nextdrawable%28%29?changes=_2_2&language=objc)
can wait up to a second, and recommends prompt release of drawables in
the [Metal best practices](https://developer.apple.com/library/archive/documentation/3DDrawing/Conceptual/MTLBestPracticesGuide/Drawables.html).
Apple's [custom Metal view](https://developer.apple.com/documentation/metal/creating-a-custom-metal-view?language=objc)
shows background rendering as an alternative to AppKit-main-thread work.

## Implementation and invariants

- Direct mode remains unchanged in behavior. Demand mode creates one
  long-lived acquisition thread for a retained CAMetalLayer lease, with
  a per-call autorelease pool. Only nextDrawable and the retained drawable
  cross that boundary. NSView, command encoders, scene resources and queue
  submission stay on the render owner.
- Single-producer/single-consumer one-element mailbox with explicit
  Idle -> Requested -> Running -> Ready -> Idle state transitions.
  Release/Acquire handoff publishes one owned drawable (or native nil);
  repeated demand cannot create more calls or queue any scenes. Normal
  hot path has no lock, allocation or blocking cross-thread join. The
  wait is deadline-limited, adaptive sleep/spin. A busy worker returns
  DrawablePending; native nil returns DrawableUnavailable.
- A caller may preflight the worker just before building/recording its
  current scene, e.g. 250 us before an absolute cadence target. It checks
  that the requested upload slot is already retired; otherwise demand
  starts only after slot retirement. The worker never knows about a
  frame's sprite/mesh/texture data. On recovery the caller submits only
  the newest scene, and deferred updates never mutate textures.
- Transfer and promptly release the worker's one retain after submission.
  Resize, VSync changes, wait-idle and destruction explicitly quiesce
  the worker before modifying/detaching the layer. These are **cold**
  operations and can still wait for a driver request; no layer settings
  are changed concurrently with that call. Suspended/offscreen rendering
  does not request drawables. Render-thread driver calls other than
  nextDrawable are not magically bounded.
- FrameReport separates render-thread acquire wait, worker native call
  duration, and ready-to-consume hold time. AcquireStats reports lifetime
  calls, nil results, worst worker native duration and pending deferrals.
- Optional Core Animation feedback uses the direct
  [Apple Blocks ABI](https://clang.llvm.org/docs/Block-ABI-Apple.html) and
  [addPresentedHandler](https://developer.apple.com/documentation/metal/mtldrawable/addpresentedhandler%28_%3A%29?changes=_2).
  Copy/dispose helpers own a retained Arc to an independent bounded 256
  sample queue. Callbacks and render polling use try-lock only; no drawable
  reference is kept to query timing later. Queue overflow/lock contention
  drops diagnostics rather than block rendering. Serial and drawable ID,
  registration, callback and optional actual presented host time are
  returned; zero presentedTime remains absent, never fabricated from GPU
  command completion. Callback registration is opt-in; driver block
  allocations are not measured by the Rust allocator.

## Candidate exploration and rejected approach

At 240 Hz, 1,800 measured mixed/graph frames, 120 warmed, 3 slots and
3 drawables. Initial demand started during each draw, no early preflight.
Aggressive prefetch requested immediately after every submission.

| Workload | Mode | p50 draw ms | p99 draw ms | Max draw ms | Accepted |
| --- | --- | ---: | ---: | ---: | ---: |
| Mixed | Direct | 0.4496 | 0.4942 | 0.6416 | 1800 |
| Mixed | Demand | 0.5302 | 0.6390 | 0.8729 | 1800 |
| Mixed | Immediate prefetch | 0.4306 | 1.7973 | 2.2547 | 1592 |
| Graph | Direct | 1.0986 | 1.5730 | 3.8885 | 1800 |
| Graph | Demand | 1.2080 | 1.3621 | 1.7027 | 1800 |
| Graph | Immediate prefetch | 1.1038 | 2.7981 | 2.8167 | 1703 |

Prefetch consumes one scarce drawable while it is not needed (median
ready hold ~3.73 ms). On this driver it produced ~1 s native acquire times
and many deferrals during otherwise sustainable capped rendering; **rejected
and removed** from final code. Late demand without preflight also costs
~80 us for handoff/wait on simple scenes; don't replace Direct blindly.

Uncapped 1,800 mixed attempts, intentionally flooded the driver, 2 ms
caller deadline for worker vs directly blocking acquire:

| Case | Accepted | Requests/s submitted | Draw p99 ms | Draw max ms | Native worker max ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Direct preserved | 1795 | 160.57 | 208.643 | 745.013 | - |
| Direct current | 1797 | 202.32 | 239.721 | 429.441 | - |
| Demand initial | 222 | 61.15 | 2.340 | 7.329 | 582.585 |
| Prefetch rejected | 223 | 61.36 | 2.223 | 2.871 | 1001.302 |

The real stall moved out of the render thread (worker max 0.58 s,
1.00 s), but frames were not presented while the driver was unavailable.
Worker mode rejects requests rather than wait; fixed-attempt runs therefore
have very different elapsed times. This is not an uncapped FPS win, or a
promise of uninterrupted visible frames. Maintain a measured sustainable
cadence. A proposed forced-exhaustion probe retaining native drawable
wrappers did not exhaust this older driver (even with scheduled presentation);
discarded that probe. The actual driver stalls above and portable blocked
producer tests provide the meaningful evidence.

Initial 250 us late preflight at 240 Hz gave mixed p50/p99
0.3865/0.4583 ms vs direct 0.4397/0.5873; 400 us gave 0.4167/0.4740.
All 2,400 requests accepted. Graph 250 us had a regression (2399 accepted,
10 missed ticks), so guard preflight with GPU slot readiness and start
normal demand after retirement. Limit first-stage spin so preflight does
not add another complete spin window.

## Final guarded demand vs direct

Same 250 us lead, 3 upload slots, 3 drawables, feedback disabled, actual
full-scene A/B. 2,400 requests per 240 Hz case, 1,800 at 180 Hz, 1,200 at 480 Hz.
The graph at 240 Hz uses the same 2.8 ms reuse/acquire deadline as the
previous scene pass. All requests below submitted, no Rust allocation or
reallocation; counts are submissions not physical refresh.

| Case | Mode | p50 ms | p99 ms | Max ms | Missed cadence ticks |
| --- | --- | ---: | ---: | ---: | ---: |
| Mixed 240 | Direct | 0.4430 | 0.5111 | 0.7175 | 0 |
| Mixed 240 | Demand | 0.4252 | 0.5111 | 1.2703 | 0 |
| Graph 240 | Direct | 1.0957 | 1.9758 | 3.9487 | 9 |
| Graph 240 | Demand | 1.0171 | 1.6653 | 2.5360 | 0 |
| Graph 180 | Demand | 0.6834 | 0.9715 | 1.2640 | 0 |
| Mixed 480 | Demand | 0.2728 | 0.5203 | 0.7095 | 0 |

Worker ready consumption p99: 2.4 us mixed 240, 14.8 us graph 240,
2.6 us mixed 480. Graph accepted interval p99 4.5881 vs direct 4.7112 ms;
max 5.8695 vs 28.5430 ms, zero cadence misses vs nine. Note substantial
run-to-run thermal/OS variability from earlier stage. Whole process CPU
time (time -l, includes setup/warmup/cleanup) mixed direct 4.96s vs worker
5.25s; graph direct 6.59s vs worker 7.09s. Worker moves latency off the
critical path, not a reduction in total CPU work. Keep Direct as default
until live integration can afford/measure the preflight; opt-in Demand is
the validated paced/isolation path. Do not use unbounded immediate prefetch.

An adjacent 1,800-request repeat at 480 Hz confirmed the higher-rate result:

| Mode | Draw p50 / p99 / max ms | Interval p99 ms | Submitted | Missed |
| --- | ---: | ---: | ---: | ---: |
| Direct | 0.3107 / 0.7638 / 1.4590 | 2.4284 | 1800 | 1 |
| Demand, guarded 250us | 0.2841 / 0.5339 / 1.3149 | 2.2720 | 1800 | 0 |

Final guarded demand deliberately uncapped (1,800 attempts, 2ms deadline):
457 submitted, 135.30/s, zero nil, 1,340 pending and 3 GPU-slot deferrals.
Native worker max **536.723 ms**, render-thread draw p99 **2.0535 ms**,
max **2.7964 ms**, accepted interval max still **537.524 ms**. This is
the final real-driver evidence for isolation, and also evidence for why
uncapped over-submission is not a viable pacing policy here.
## Actual display feedback limitations

Immediate mixed 240: direct and demand each received 1,320 callbacks
including warmup, all captured, zero lost queue samples; all reported
zero presentedTime. VSync 60 also received 720/720 callbacks for each,
all zero presentedTime. The remotely tested Mac display power state was
observed asleep outside the test processes, despite temporary caffeinate
assertions during tests; these results establish correct callback
registration/lifetime and absence handling, **not scanout timing**.
Present timestamps require an active desktop/driver providing them.
They must never be replaced by CACurrentMediaTime or GPUEndTime when absent.

The final independent AppKit stress/lifecycle probe submitted uncapped
requests, switched to suspended/resize/restored, and verified the newest
green frame's exact readback after pressure; VSync toggles and feedback
drain passed for both modes. Stress direct 1,200 attempts 713 submissions,
max draw 11.195 ms; worker 377 submissions, max 2.070 ms (GPU slot deferral
also dominates this compact workload). Both recovered and allowed playback
of subsequent paced frames. No fake forced-pool-stall assertion remains.

## Parity / final disposition

The guarded worker completed all 900 scene captures (8,294,400 pixels)
against the defined reference from the previous pass and 30 compact
captures (276,480 pixels), no differing channels. This includes updated
video, models, depth, mipmaps, retained targets, ordered composition and
explicitly defined forward target initialization. The original unmodified
native reference still has the one undefined-allocation case documented
in the scene report. Final release binary SHA-256:
scene `ba8beb90c0278c8dde6e7e3b8be2c8998bd9f75006ba27729279f69bae7de1be`;
compact `5752ec8b54a22df63948f713277fd3a38e4b0c8df82951c3cdcb1dfadb597747`.

13 portable unit tests, 14 on macOS including bounded feedback, strict
x86-64/arm64 macOS Clippy checks, existing scene GPU lifetime coverage,
dependency tree, architecture isolation test. Deterministic worker tests
prove one bounded outstanding request, deadline deferral while blocked,
nil/recovery, quiescence and release during both ready and in-flight
shutdown. Actual AppKit stress/recovery passed; feedback counts are real
callbacks, actual displayed timestamps unavailable.

Retain Direct and guarded Demand only. Demand is a useful opt-in for the
live integration with late preflight; avoid auto-enabling a worker for
callers that don't use the lead. Direct is the conservative API default.
Presentation feedback opt-in is diagnostic. Future work: run the actual
Deadsync facade/app with paced acquisition preflight, choose a measured
sustainable rate under full-game GPU pressure, and verify actual display
feedback on an active display. No production backend or audio clock changed.

See README for probe and A/B commands; raw logs remain in
target/metal-preview-ab and the isolated remote scratch directory.