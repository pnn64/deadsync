# OpenGL deadline preview: ordered scene and streaming pass

## Contract and reference

Third standalone preview pass. Keep the compact renderer intact and expand the
independent desktop GL 3.3+ implementation towards the engine's real scene
contract. No change to the production backend or game clocks. The new API has
no Cargo dependencies. The benchmark bridge and fixtures use the actual native
engine types but are built outside the workspace package's dependency graph.

Preserved native reference: `target/gl-preview-scene-ab/baseline.exe`, SHA-256
`D168B4D5CBBE980A2F75DA9938A26B170E0694FF213D23C35053C93861E43AD0`, built from
`c2936e109` production GL code with the scratch A/B host, compiler Rust 1.100.0,
Windows x64, full LTO and release optimization. Same GTX 1650 SUPER / NVIDIA
610.88, nominal 240 Hz monitor as the preceding passes. Immediate swap.

Primary objective: complete frames with minimal latency and bounded submitted
work. Secondary objective: uncapped throughput. Keep pixel output exact and
avoid per-frame Rust allocation. An accepted presentation is a swap request,
not measured scanout; scheduling/driver stalls are still possible.

## Implementation

- Add `scene::SceneRenderer` separately from the compact atlas renderer. Full
  100-byte sprite and 24-byte mesh records have identical native layout. The
  sprite VAO packs ten original fields into seven attributes, uses vertex ID
  for quad geometry, and uses base-instance draws when advertised; on older GL
  the VAO attribute offsets select the run. Retain final painter order.
- Full transforms, UVs, edge fades, mask, five blend modes, per-run cameras,
  native clear/color-mask behavior, RGBA and three R8 planar YUV420 images
  with per-update conversion coefficients, nearest/linear, clamp/repeat.
- Bounded generation-checked texture arena. Dynamic images must retain their
  shape/format, with updates supplied before draws. Validate all ranges,
  handles and planes first; no updates are applied to rejected, suspended,
  or busy/deferred frames. Resources created/deleted on loading boundaries.
- Two preallocated upload slots by default (one to three supported). Fence
  waits, buffer re-use, optional GPU queries and capture are explicit.
  Persistent mapping when supported; fixed-store SubData for old drivers.
  No unconditional context finish in the normal frame path.
- Choose a single physical image per dynamic asset by default. GL orders
  writes and reads on the same context. An optional version ring is retained
  for diagnostic comparisons; its last-use serials prevent writing to images
  still consumed by an outstanding submission and preserve the latest image
  on frames with no update. It is not a default memory multiplier.

## Actual pixel comparison

The scratch host uses native `RenderFrame` records and the existing Vulkan
scene parity fixture, adapted to cover this pass's main-pass subset. Textured
meshes and render-target operations are deliberately excluded; there is no
claim of parity for those features. It exercises transforms, painter order,
blends, camera fallback, switching sampler policies, and RGBA/YUV420 texture
switching, followed by 48 frames alternating updates and retained images.
Each backend wrote 168 complete 96x96 RGBA captures. All bytes matched for
compatibility persistent Ring, Ring SubData/mapped/orphan, Single persistent,
and actual GL 3.3 core with base-instance disabled and SubData. An experimental
persistent pixel-unpack path also matched every pixel with single and ring
images, but is not retained (see below). No tolerance or hash-only acceptance.

## Timing

Visible 960x540, 1,025 sprites (video background + 64 batches of 16), 73 ordered
operations including eight mesh runs. Use actual engine instance records,
4x4 RGBA and 640x360 YUV420 updates on 75% of measured frames (345,664 bytes
on an updated frame). 120 warmup frames. Draw time includes texture updates,
geometry upload, recording, fences and swap. The preview converts small
operation/camera arrays in pre-reserved host storage outside that draw timer;
requests/s and accepted intervals also include the conversion. Native
`pressure` enables its existing `glFinish` policy; `no-pressure` does not.
The preview always bounds explicit submitted slots independently of this flag.

Initial 2,400-frame comparisons:

| Backend / strategy | 240 Hz p50 ms | p99 ms | max ms | Missed ticks | Uncapped req/s | Uncapped p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Native pressure | 1.0900 | 2.2251 | 3.3626 | 1 | 950.35 | 1.9072 |
| Native no-pressure | 0.1076 | 0.2478 | 1.3891 | 0 | 1273.04 | 1.1271 |
| Preview Ring persistent | 0.1380 | 0.4358 | 2.0507 | 0 | 1179.31 | 1.3614 |
| Preview Ring SubData | 0.1143 | 0.3368 | 1.5091 | 0 | 1277.41 | 1.1333 |
| Preview Ring mapped | 0.2388 | 0.4433 | 1.5286 | 0 | 942.94 | 1.5123 |
| Preview Ring orphan | 0.1340 | 0.3482 | 1.6974 | 1 | 1217.20 | 1.1983 |
| Preview Single persistent | 0.1188 | 0.3387 | 1.4066 | 0 | 1318.62 | 1.1323 |

Follow-up 4,800-frame runs, after removing redundant active-texture changes
and repeated lookups in adjacent identical texture runs. Also compared an
explicit preallocated coherent pixel-unpack buffer per slot (PBO):

| Backend / strategy | 240 Hz p50 ms | p99 ms | max ms | Missed ticks | Uncapped req/s | Uncapped p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Native pressure | 1.1363 | 2.0624 | 4.1809 | 30 | 969.20 | 1.8020 |
| Native no-pressure | 0.1194 | 0.4023 | 1.8963 | 0 | 1072.22 | 1.4765 |
| Preview Single persistent, client pixels | 0.1370 | 0.4878 | 2.2782 | 0 | 1124.68 | 1.4738 |
| Preview Single SubData, client pixels | 0.1522 | 0.7085 | 3.7658 | 0 | 1062.08 | 1.4848 |
| Experimental Single PBO | 0.1268 | 0.7614 | 2.8670 | 1 | 1147.88 | 1.4791 |
| Experimental Ring PBO | 0.1102 | 0.4257 | 2.4764 | 0 | 1114.25 | 1.4162 |

All preview submissions in these runs were accepted. The chosen client-memory
Single + persistent geometry path gave zero missed 240 Hz ticks and zero draw
overruns in both runs. Uncapped throughput was 16–39% above native pressure and
3.6–4.9% above native no-pressure in these runs. The 240 Hz p99 was substantially
better than native pressure but **worse than native no-pressure**. Follow-up
accepted interval p99/max were 5.1392/8.0260 ms vs native pressure
6.5676/8.9419 ms and native no-pressure 4.4835/7.6872 ms. This is not proof of
improved smoothness in every mode; presentation tails remain the limiting
resource. Background variation between series is evident in the native
uncapped baselines. Do not claim the preview replaces native GL yet.

PBO staging is **rejected** for now: the small uncapped difference versus the
single-image client path was not a repeatable win, Single PBO missed a tick
and had worse capped p99, and Ring PBO incurs duplicate images and staging
storage without a clear overall improvement. The code and option were removed.

Final build after removing the PBO implementation: 4,800/4,800 frames
accepted at 240 Hz, 239.88 requests/s, draw p50/p99/max
0.1469/0.7867/2.9586 ms, two missed cadence ticks, zero draw overruns.
Uncapped: 1,201.95 requests/s, draw p99 1.3596 ms, max 2.8928 ms.
The allocation-counting scratch host reported **zero Rust allocations and
reallocations** in measured render calls (including bridge conversion) in
both cases. This does not measure driver-internal allocations. The two
missed ticks in the final run reinforce that it is too early to call the
preview stutter-free.

Final compatibility and GL 3.3 core/SubData/base-offset reruns each matched
all 168 native capture files. Actual-context checks additionally verified
stale ID rejection, invalid-update atomicity, suspended update no-op, resize
to 101x79 and exact restoration, and idle. The original compact demo also
passed its GPU capture suite and 120 uncapped frames with zero Rust
allocations, no deferred frames. The 17 release unit tests, Clippy with
warnings denied, isolated-dependency architecture test, and library checks
for Windows x86, Linux x64, and macOS arm64 passed. Native GL runtime testing
was on Windows x64 only.

Raw logs and preserved comparison binaries are under `target/gl-preview-scene-ab/`.
See the crate README for reproduction commands. Future timing should use
actual chart traces with window/event handling and the same pressure policy,
including actual old desktop GPUs and multiple refresh rates.

## Remaining work

Textured mesh geometry/instances, Lua AFT/render target graph and feedback,
additional sampler policies including mipmaps, full texture replacement and
resource lifetime parity, real gameplay integration, and native non-Windows
context/surface factories. The existing DeadSync renderer and compact preview
remain independent. No new menu option or production backend replacement.
