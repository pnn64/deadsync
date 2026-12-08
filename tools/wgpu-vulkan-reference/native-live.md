# Pass 7: live gameplay and deadline tails

The previous passes established pixel equivalence and isolated GPU
pacing, but precomposed frames do not exercise song audio, the actual
gameplay runtime or the application's redraw scheduler. This pass
uses the existing shipping-path `--perf-case` entry, with identical
executables, settings, charts, display and audio devices for both
renderer selections. No external dependency was added. The production
renderer selection remains unchanged.

## Exact per-frame evidence

Explicit fixed-frame performance cases now emit `frames.csv` alongside
their existing schema-1 `result.json`. The periodic trace's histograms
and JSON contract are unchanged. The trace reserves its complete sample
vector before recording; recording appends fixed-size samples without
formatting, file I/O or Rust allocations. CSV formatting and writing
happen after the measured frames. Normal game sessions do not allocate
this vector. There is no histogram ceiling for recorded intervals;
the aggregate's average and worst interval are checked against the CSV.

The CSV records the frame interval and existing redraw, composition,
upload, draw, acquire, queue submit, present and wait timings (µs),
vertex count, submitted/completed present IDs (zero if unavailable), display-clock
error (µs), observed GPU-completion interval (ns), and in-flight image
count. `flags` is a bit mask: bit 0 display catching up, bit 1 waited
for image, bit 2 back pressure, bit 3 queue idle wait, bit 4 suboptimal.
A zero submitted ID is counted, not removed from the sample set.
The Python runner uses nearest-rank p99.9 and exact worst intervals,
counts intervals over 4.167, 8.334 and 16.667 ms, and splits each run
into elapsed-time quarters to expose changes in tail behavior.

```powershell
cargo build --locked --profile local --bin deadsync --features native-wgpu-vulkan-preview
python tools/wgpu-vulkan-reference/compare-live.py target/local/deadsync.exe <case.json> --runs 2
```

Use the existing strict `--perf-case` manifest schema (see
`crates/deadsync-shell/src/live_case/wire.rs`). Each case must have an
explicit, fully normalized `deadsync.ini` and the actual simfile,
music and chart hashes. The game will reject changed configurations,
different runtime configuration/display/audio identity or a mismatched
chart. Obtain the canonical 16-digit chart hash from the local chart
parser or RSSP JSON report. Set the reference renderer string to
`Vulkan (wgpu)` for both runs. The runner copies only the case's INI
into a fresh isolated data root per run, writes a resolved manifest,
toggles the native preview environment variable, and preserves the
full console log, runtime log, JSON and CSV. It checks which backend
was actually selected. It never changes the normal game's config or
scores. Disable online integration and updating in test configs.
No concurrent compiles or benchmarks should run during timing.

## Live test environment and workload

Windows x64, Intel Xeon E5-2696 v4, 44 logical CPUs, NVIDIA GTX 1650
SUPER driver 610.88, Rust 1.100.0. Same feature-enabled `local`
profile executable (release optimization, ThinLTO), based on
`bb94803e7`. A visible 1600x900 window on the 240 Hz primary display;
Simply Love, default gameplay profile (`cel` noteskin), baked song
Lua, autoplay, shared WASAPI at 48 kHz, device+QPC clock. Master
volume is zero to avoid disruptive sound, but the actual audio stream
and clock run. Each case warms for 1,440 gameplay frames and records
24,000 subsequent frames (approximately 100 seconds of real song
time). Mailbox is capped at 240 FPS; FIFO is refresh-limited with
no software FPS cap. No screenshot readback occurs during timing.

The user's installed real songs are not copied into the repository:

| Song | Chart | Chart hash | Simfile SHA-256 | Music SHA-256 |
|---|---|---|---|---|
| Dyscontrolled Galaxy | Challenge 16 | `0c89daaf7e2be484` | `05a7c6810a906e1f1f3213500f1790031ba0afdf87d1cf5e728e6e7b745ddc08` | `fbf253fe0e2876f2e0fbabeaf39cbe98a99e86c75ad9e16bd8978a459b0f2f6d` |
| 280-MODS-[MASTER] Sharkmode | Challenge 13 | `f13226ac1b5eedcc` | `212926aba5367e711656a8836025a4852a8c011db86e615ce7fde9262defbe85` | `921489a98efdafc5ed4dff7aa47f033f44ca91c9549cbe9f6264258b6fca4c20` |

These actual Lua songs execute the complete app's startup, chart
compilation, gameplay initialization, audio, composition, drawing and
presentation. Compile-time and asset-prewarm times are outside the
frame measurement boundary. Live frames are time-driven and need not
have identical per-frame vertex counts; the prior deterministic
627-capture comparisons and gameplay fixture establish pixel parity
separately. This is not physical scanout or audio-to-display latency
measurement.

## Initial live comparison (pass 6 renderer)

The first three paired runs account for all 72,000 measured frames per
backend. The same executable SHA-256 was
`2c368fe57bddce63d85682bb515fb71c5833b7fdb05dc3113b82bd28aee636da`.
Results in milliseconds (one long run per backend/case):

| Case | Backend | Frame p50 | p95 | p99 | p99.9 | Max | Draw p99 | >8.334 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Dyscontrolled mailbox | WGPU | 4.156 | 4.759 | 5.195 | 5.852 | 10.860 | 2.166 | 4 |
| Dyscontrolled mailbox | Native | 4.159 | 4.647 | 5.099 | 5.681 | 6.806 | 1.595 | 0 |
| Dyscontrolled FIFO | WGPU | 4.166 | 4.365 | 4.535 | 4.880 | 8.577 | 4.080 | 1 |
| Dyscontrolled FIFO | Native | 4.166 | 4.333 | 4.470 | 4.766 | 5.710 | 4.005 | 0 |
| Sharkmode mailbox | WGPU | 4.161 | 4.574 | 5.019 | 5.686 | 9.945 | 1.830 | 2 |
| Sharkmode mailbox | Native | 4.161 | 4.536 | 5.074 | 5.630 | 10.943 | 1.571 | 1 |

No capture reported a missing submitted ID, a >16.667 ms interval,
an audio underrun, a clock fallback or audio timing sanity failure.
Display-clock error p99 was 21–23 µs and no frames reported display
clock catch-up. Native reduced draw p99 in all cases. Native had one
interval above two refresh periods versus seven on WGPU, but the
Sharkmode maximum was slightly higher. The worst WGPU Dyscontrolled
mailbox frame spent 7.365 ms in the GPU wait, whereas the largest
native Sharkmode interval included 7.113 ms before redraw and 3.382
ms in present. No conclusion about universal rare-stutter rates can
be made from one pair on one GPU.

The initial trace also identified additional growth in the native
main textured-mesh staging Vec during live Lua playback: 8 growths
versus 2 on WGPU for Dyscontrolled, despite normal prewarming. The
native scene had started with an empty CPU-side mesh upload vector;
WGPU reserves 1,024 vertices and 64 geometry slots at construction,
and reserves 256 entries in its retained mesh cache index. These
are the existing WGPU initialization capacities, not song-specific
tuning. The native preview now uses the same initial main mesh stores.
Offscreen staging retains its existing lazy growth behavior.

## Measured mesh-staging reserve change

The two repeated 24,000-frame Dyscontrolled cases used the optimized
native preview with only the scene's initial mesh storage changed.
The retained reference executable and first native traces are above;
the new executable SHA-256 is
`5b20e3327e9eb866be0d72d3106c38905c8f7cda3e094cbd7c57cb1e330aee79`.

| Case | Backend | Draw p99 ms | Frame p99 ms | Frame p99.9 ms | Max ms | >8.334 ms | Mesh staging growths | Total growths |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Dyscontrolled mailbox | WGPU | 2.166 | 5.195 | 5.852 | 10.860 | 4 | 2 | 7 |
| Dyscontrolled mailbox | Native before | 1.595 | 5.099 | 5.681 | 6.806 | 0 | 8 | 13 |
| Dyscontrolled mailbox | Native reserved | 1.596 | 5.071 | 5.544 | 6.639 | 0 | 2 | 7 |
| Dyscontrolled FIFO | WGPU | 4.080 | 4.535 | 4.880 | 8.577 | 1 | 2 | 7 |
| Dyscontrolled FIFO | Native before | 4.005 | 4.470 | 4.766 | 5.710 | 0 | 8 | 13 |
| Dyscontrolled FIFO | Native reserved | 4.022 | 4.490 | 4.835 | 6.668 | 0 | 2 | 7 |

Both final native runs submit every frame; the actual captured time
is 99.990/100.001 seconds. No interval exceeds 8.334 ms and no audio
underrun, fallback or timing sanity failure is reported. Display-clock
absolute p99 stays between 22 and 23 µs in each elapsed-time quarter,
with no measured catch-up. The reserve change removes six avoidable
mesh staging growths without imposing song-specific capacities. FIFO
tails vary slightly between the two native runs but remain below this
WGPU sample. The final Sharkmode rerun was minimized during the run;
it was stopped and excluded, rather than counting the background or
partially captured workload as a completed benchmark. The first full
Sharkmode A/B above remains valid for the preceding native revision.

After changing the reserve, the 627 application-facade raw captures
again matched byte for byte. A repeated asset-pressure smoke check
also matched `e31b4fca59d90e5e`: WGPU 138.225 ms versus native 72.937
ms for create + load + draw + idle, and 98.453 versus 32.836 ms for
1,024 replacements. These single samples corroborate the allocator
pass rather than replacing its three-run measurements.

The raw trace unit tests (including exact large intervals, fixed
sample count, no capture-vector growth and existing histogram
semantics) pass all eight tests. The local results, canonical
case templates and logs are in `C:/temp/deadsync/wgpu-live-ab`.

## Acceptance boundary

The measured native game renderer is consistently faster in typical
and p99 draw cost, and its observed two-refresh-period misses are
fewer on this host. That is encouraging for the original stutter
reports. The samples remain one machine, single song sessions and
GPU-completion timing, not long multi-song sessions or scanout. The
normal Vulkan (wgpu) choice must still use the reference by default;
keep both paths until wider driver/device negotiation, live-session
and hardware validation justify promotion. The non-Vulkan WGPU
backends still use WGPU, so no dependency removal is implied.

See [pass 8](native-adapter.md) for the subsequent adapter/device
negotiation work.
