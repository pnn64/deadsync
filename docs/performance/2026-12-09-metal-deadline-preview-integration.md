# Metal (Preview): Deadsync integration

This pass brings the independent zero-Cargo-dependency Metal scene renderer
into the macOS video renderer selection. Native Metal remains available and
unchanged. It follows `rust-maximum-performance.md`: compare actual producer
records and ordered output, count accepted frames separately from attempted
frames, preserve the audio clock and renderer configuration, and do not pass
off GPU submission or completion as scanout.

## Integration contract

- The macOS-only `deadlib-render` facade adapter borrows layout-checked
  sprite/mesh/model records, preserves painter order and local cameras,
  resolves retained geometry with the existing producer cache contract, and
  reuses scratch storage. Stream and logical texture arenas grow at the
  high-water mark; there is no fixed producer-scene truncation.
- Initial and dynamic RGBA/YUV texture uploads use reusable shared Metal
  staging. Enqueue copies each source once, generation checks the shape,
  and coalesces repeated pending updates. An accepted command transfers
  queued images before drawing, and its retired GPU slot supplies a
  reusable staging allocation. Deferred frames preserve pending bytes;
  deletion removes pending updates for the retired handle. Cold startup
  flushes batches at a 16 MiB threshold, and explicit idle flushes pending
  work. The normal draw never drains the entire GPU queue.
- Three stream/command slots and three drawables; the demand worker begins
  just before screen composition when its next slot is reusable. Two
  milliseconds of GPU-slot/drawable wait budget after bridge preparation;
  deferred draws sample a fresh scene next time. Same song clock, audio
  runtime, frame limiter and VSync switch. The preview deliberately does
  not insert a blocking full-queue back-pressure wait.
- Same readable drawable configuration as native Metal for screenshots.
  Capture is explicit; a deferred attempt retains the request. Zero-size
  suspension, restore, monitor backing scale, VSync, texture disposal and
  shutdown follow the facade lifecycle. Physical scanout timestamps are
  not synthesized from GPU completion.
- Renderer choices, canonical INI values and statistics overlay support
  `Metal (Preview)` on macOS only. Unavailable-platform config aliases
  resolve to the portable GL choice.

## Correctness on real hardware

Intel HD Graphics 5000, dual-core Core i5-4260U, 4 GB RAM, macOS 11.7.11,
x86_64, Rust 1.100.0. Both modes use the public `deadlib-render::Backend`,
the same optimized fat-LTO A/B host and the same deterministic fixture
records. 900 readbacks at 96x96 (8,294,400 pixels):

| Workload | Captures | Exact vs native |
| --- | ---: | ---: |
| Interleaved sprites, triangles and RGBA/YUV updates | 168 | 168 |
| Textured material/depth/blend matrix | 168 | 168 |
| Mipmapped sampling | 24 | 24 |
| Ordered AFT graphs | 540 | 539 |

The only native mismatch is the already-diagnosed frame 0538, a forward
read of newly allocated, uninitialized private target memory (12,711 byte
channels differ on this run; maximum delta 94). Comparing all 540 preview
AFT captures against the earlier native diagnostic reference that explicitly
initializes that forward-read target produced **zero differences**. Thus all
900 defined reference images are identical; the preview does not expose
undefined allocation contents. This preserves the defined behavior from the
second and third passes rather than redefining a native uninitialized read
as a golden pixel value.

The real GPU integration tests passed both offscreen lifecycle cases:
pending/coalesced image data, stale texture generations, growth, invalid
and suspended frames, slot reuse, resize and explicit idle. The public
facade lifecycle test passed 1,030 additional textures, over-default stream
capacities, retire/replace, same-pixel growth, suspension and deferred
screenshot restoration, and VSync toggles.

Portable unit tests (13), Windows renderer/theme/config checks and targeted
renderer config/choice tests, x86_64 macOS facade compile and strict
Clippy, arm64 macOS standalone compile, and dependency/bridge guard pass.
The independent crate's Cargo dependency tree contains only itself.
The unrelated existing Vulkan upload architecture guard still fails;
no Vulkan source was modified.

## Optimized facade A/B

The preserved host executable SHA-256 is
`667c3e9153ca1b2de0cb8261f9156504afd07d91a071845a62d292c120d42c01`.
Both backends use the same executable, readable drawable configuration, a
960x540 window, VSync off, immediate policy, 120 warmup requests, and the
same actual producer streams with 75% of frames updating video and RGBA
images. Each row is the range of two interleaved runs (native, preview,
preview, native). Timing runs were isolated from the full application
compiler, including a short pause of the isolated baseline compile.

| Workload | Backend | Submit count per run | Draw p50 ms | Draw p99 ms | Accepted interval p99 ms | Max draw ms | Missed ticks |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Mixed 240 Hz, 2400 requests | Native | 2400 | 0.842–0.884 | 0.987–1.083 | 4.763–4.861 | 1.054–1.379 | 0 |
| Mixed 240 Hz, 2400 requests | Preview | 2400 | 0.395–0.395 | 0.418–0.418 | 4.279–4.284 | 0.593–0.635 | 0 |
| Three-target graph 240 Hz, 2400 requests | Native | 2400 | 1.546–1.581 | 1.748–1.891 | 4.948–5.035 | 2.273–3.583 | 0 |
| Three-target graph 240 Hz, 2400 requests | Preview | 2400 | 1.046–1.065 | 1.412–1.506 | 4.394–4.431 | 1.701–7.087 | 0–1 |

All 9,600 measured attempts per backend submitted. Both have zero measured
Rust allocations/reallocations after warmup. The mixed draw p99 fell
58–61%; the heavy graph p99 fell 14–25% across the observed ranges.
Accepted frame interval tails also improved. The second preview graph run
contained an isolated 7.087 ms draw and 10.187 ms submission gap: the
preview is not a hard real-time or zero-stutter guarantee.

At 480 Hz on the same mixed scene, both preview runs submitted all 1,800
requests without missed ticks. Native had 0 and 4 missed ticks.

| Mixed 480 Hz | Native | Preview |
| --- | ---: | ---: |
| Draw p50 ms | 0.589–0.591 | 0.277–0.305 |
| Draw p99 ms | 0.976–0.980 | 0.469–0.530 |
| Accepted interval p99 ms | 2.638–2.665 | 2.256–2.267 |
| Max draw ms | 1.330–6.498 | 0.693–0.913 |
| Actual submitted/s | 477.77–478.83 | 479.61–479.62 |

The deliberately uncapped mixed case (1,800 **attempts** per run, not
equal run duration) is important: the native layer stalls for hundreds of
milliseconds. The bounded worker lets the render thread keep running
and samples fresh frames on recovery.

| Uncapped mixed | Native | Preview |
| --- | ---: | ---: |
| Submitted attempts | 1800 | 520–659 |
| Actual submitted/s | 95.61–141.61 | 157.56–207.99 |
| Draw p99 ms | 272.261–406.280 | 2.072–2.078 |
| Max draw ms | 784.718–890.156 | 2.337–2.424 |
| Accepted interval p99 ms | 331.240–483.933 | 2.417–3.415 |
| Max accepted interval ms | 784.775–890.208 | 601.995–808.785 |

The preview does not eliminate the compositor/driver stalls: it avoids
blocking the app while they occur. The large accepted-frame gaps still
exist. These runs do not imply 480 Hz physical refresh, or guarantee
uninterrupted display at arbitrary uncapped rates. For the tested GPU,
a sustainable cap avoids the enormous uncapped driver stalls; no cap is
imposed by the backend. Both paths allocated zero Rust heap storage in
the measured calls.

Raw early parity and timing logs are preserved on the Mac under
`~/deadlib-metal-preview-ab-20261209/target/metal-preview-ab/facade-early-parity/`
and `facade-early-timing/ab.log`. The wrapper's `lifecycle` output is
`facade-lifecycle-early.log`. All timings refer to application/driver
submission, not a measured displayed refresh (the remote display was asleep).

## Actual application: Dyscontrolled Galaxy

The full Deadsync application was built on the same Mac from HEAD
`eb071863209e04b8c0e4a273d7b42c57edfaca88` plus just the Metal integration
files. The unrelated in-progress Lua changes in the Windows worktree were
not copied. The isolated source and executable are at
`~/deadsync-metal-preview-integration-20261209/`.

The very long complete ThinLTO baseline link was stopped in favor of
a same-executable comparison: the native renderer code is unchanged,
and both paths are present in the candidate. Apple's clang/ld 13 could
not read Rust 1.100's LLVM 23 bitcode on a non-final-LTO link. The bundled
LLVM 23 ld64.lld succeeded with whole-program IR optimization disabled,
retaining the optimized dependency build. Exact build command:

```sh
lld="$(rustc --print sysroot)/lib/rustlib/x86_64-apple-darwin/bin/gcc-ld/ld64.lld"
cargo rustc --profile local --locked -j2 --bin deadsync -- \
  -C lto=off -C "link-arg=-fuse-ld=$lld" \
  -C link-arg=-Wl,--lto-O0 -C link-arg=-Wl,--thinlto-jobs=2
```

SHA-256 of the executable `preview-deadsync`:
`4b41fa07d291fa56e65a31782343213e926fd74002c5cdf062fe6627a1a5d361`.
This is an optimized same-executable game-path check, **not** a
shipping whole-program LTO comparison; the separate facade benchmark
above does use fat LTO.

The existing `--perf-case` harness validated the same installed
Dyscontrolled Galaxy Challenge dance-single chart
(`0c89daaf7e2be484`), single P1 autoplay, 1.0x music rate, default
profile and noteskin, 854x480 physical window, 60 Hz reported monitor
(`Monitor #40178`), VSync off and immediate mode. Actual native
CoreAudio shared output at 44,100 Hz, no fallback. The isolated canonical
INIs differed only in VideoRenderer. The manifest verified SHA-256
`05a7c6810a906e1f1f3213500f1790031ba0afdf87d1cf5e728e6e7b745ddc08`
for steps.ssc and
`fbf253fe0e2876f2e0fbabeaf39cbe98a99e86c75ad9e16bd8978a459b0f2f6d`
for audio. Both loaded and compiled the demanding Lua chart (over 30,000
eases and 89 overlays) and entered the actual Gameplay screen.

240 warmup frames, 2,400 measured frames per run; interleaved native,
preview, preview, native at 120 FPS; one additional uncapped run each.

| Actual application | Native | Preview |
| --- | ---: | ---: |
| 120 FPS accepted/s | 119.99–120.00 | 120.00–120.01 |
| 120 FPS draw p50 ms | 0.294 | 0.248–0.249 |
| 120 FPS draw p99 ms | 0.474–0.555 | 0.408–0.439 |
| 120 FPS frame interval p99 ms | 11.452–11.470 | 11.458–11.459 |
| 120 FPS max frame interval ms | 11.681–13.217 | 13.573–13.943 |
| Uncapped accepted/s | 843.31 | 835.72 |
| Uncapped draw p50 / p99 ms | 0.193 / 0.375 | 0.164 / 0.380 |
| Uncapped frame interval p99 / max ms | 1.828 / 2.216 | 1.668 / 4.495 |

All six cases produced fully validated JSON and raw CSV artifacts, with
zero deferred frames and zero audio underruns. Capped gameplay median
draw cost is about 15% lower, the draw tail improves, and overall frame
interval p99 is essentially unchanged by the renderer (the shell/OS
cadence dominates at this cap). The short uncapped chart segment is
about 0.9% lower in throughput, with a lower p99 interval but a worse
maximum. It is not evidence that the preview is a universal FPS win.
Retain the native backend, and do not claim all-session stutter-free
physical scanout.

### Longer 240 Hz actual gameplay

A separate pair used 480 warmup and 10,800 measured frames (45 seconds of
gameplay after warmup), same chart and runtime identity:

| 240 FPS actual chart | Native | Preview |
| --- | ---: | ---: |
| Submitted / attempted | 10800 / 10800 | 10800 / 10800 |
| Accepted/s | 240.03 | 240.01 |
| Draw p50 ms | 0.277 | 0.235 |
| Draw p99 ms | 0.446 | 0.400 |
| Max draw ms | 2.061 | 2.128 |
| Frame interval p99 ms | 5.188 | 5.194 |
| Max frame interval ms | 6.167 | 8.799 |
| Audio underruns | 0 | 0 |

The preview's draw median is 15.2% lower and p99 10.3% lower even with
the gameplay/Lua/video producer. Both submitted every frame. The worst
preview frame interval at row 1973 is predominantly a 7.478 ms redraw gap;
that row's draw took 0.368 ms (previous draw 0.532 ms), so it is not a
long backend wait. The native maximum at row 3018 was 6.167 ms with
2.061 ms draw. The application frame scheduler/OS wake cadence remains a
separate source of jitter; optimizing the Metal backend cannot promise
to remove it.

All eight actual application cases passed the strict harness (36,000
measured frames total, zero deferred and zero audio underruns). Raw
manifests, canonical test settings, result JSON, frames CSV and logs are
in `~/deadsync-metal-preview-integration-20261209/live-{native,preview}/`.
The exact same executable was used for all native and preview tests.
The game and benchmark paths provide a strong opt-in preview gate:
defined rendering output is unchanged, the relevant capped renderer
cost and accepted interval tails improve in the synthetic release A/B,
and the real game sustains its configured caps with lower draw cost.
Keep native Metal available because full-game frame cadence and raw
uncapped throughput are not improved in every measurement. No default
renderer, frame limiter or audio timing policy was changed.
