# Native render upload bytes

Baseline `9f542d81b`, bytemuck 1.25.2. All five direct first-party
runtime dependencies on bytemuck have been removed. The native
implementation lives in `deadlib-render-core::upload`, uses only
`core`, and introduces no crate or dependency. The render-core
dev-dependency is a pinned independent parity oracle. Bytemuck
remains transitive through image, rustmaniax-sdk, naga-types, wgpu,
wgpu-core, wgpu-hal and wgpu-types.

## Behavior and implementation

- Read-only, host-endian byte views borrow already initialized GPU records
  and arrays, without allocation, conversion or alignment checks.
  The marker trait requires copyable, padding-free fields with valid bits
  and no pointers. A C-layout declaration macro checks every field's marker,
  offset and the total size at compile time; both internal and tail padding
  are rejected. Vertex and instance layouts (24, 60, 100, 184 bytes) and
  WGPU vertex/Vulkan push records retain their original ABI.
- WGPU uses the canonical render-core sprite and textured mesh instance
  types rather than duplicate layouts. OpenGL's typed matrix uniform
  calls borrow the native matrix's 16 column-major float lanes directly.
  Vulkan and Metal use the same upload byte representation.
- Projection staging borrows the fallback matrix, invalidates empty offscreen
  staging without walking camera sets, compares contiguous camera spans when the stride is 64, and skips redundant comparisons
  when a size change already requires uploading. Padded slots retain
  their exact previous alignment padding, and each offscreen pass retains
  its adjacent fallback and original binding range. Cache-hit decisions
  are bitwise (including NaN payloads and signed zero). The GPU transfer
  contract and ordering of every shader-visible byte are unchanged.
- Fixed-size equality uses in-bounds, unaligned SSE2 integer loads on
  targets that provide SSE2, including overlapping tail loads where needed.
  Other targets use exact slice equality. No new hardware feature is
  required. Structural frame comparison checks the first record and
  short slices directly, and larger lists in ~4 KiB blocks, retaining
  the first mismatching section, record index, field and count behavior.
  The semantic frame comparator uses the same exact representation.

## Release performance

Rust 1.100.0, x86_64-pc-windows-msvc, Intel Xeon E5-2696 v4,
opt-level 3, fat LTO, static CRT, panic abort. Before modifying the
production sources, three old/old pairs were recorded from the exact
baseline source. The initial candidates with slower small projection and
mismatch cases were rejected. Final timings are seven alternating pairs
using the old/final implementations of the actual WGPU CPU staging
functions (including the new borrowed fallback argument) and the actual
render-core structural comparator with its test-util feature. The old
core is a separate snapshot. Inputs and outputs are black-boxed, and
staging flags and complete buffers are compared with the old functions
before measurement. Allocation is reused in the timed repeated stage
calls; the resize cases include changing the vector length.

Median elapsed time per call, nanoseconds. Speedup is old/new median;
the category geometric means below instead use the median paired
ratios with equal weight per case. These are CPU-side measurements,
not GPU frame-rate claims.

- Main projection staging: **2.08x** across 32 cases.
- Offscreen projection staging: **1.79x** across 16 cases.
- Structural render frame comparison: **1.33x** across 15 cases.
- Raw byte view plus memory copy: same generated code. The raw-copy
  pair was an old/old equivalent control; LLVM aliases the old and new
  view symbols and deduplicates the copy runner (see below).
  All 63 changed staging and comparison cases have faster medians.

### Main and offscreen projections

Main modes: unchanged, one changed camera at midpoint, resizing between
half/full count, or all cameras changing. Main iterations: 2,500,000
divided by camera count plus fallback. Offscreen iterations:
2,500,000 divided by max(total matrices, 1), with no offscreen targets, identical
camera sets or one
changed midpoint camera in the midpoint pass. Each set has its own
fallback. Both packed and common 256-byte alignment are measured.

| Stride | Cameras | Mode | Old ns | Native ns | Speedup |
|---:|---:|---|---:|---:|---:|
| 64 | 0 | unchanged | 15.00 | 9.52 | 1.58x |
| 64 | 1 | unchanged | 22.09 | 14.33 | 1.54x |
| 64 | 1 | one changed | 22.09 | 17.20 | 1.28x |
| 64 | 1 | resize | 22.00 | 13.64 | 1.61x |
| 64 | 4 | unchanged | 45.97 | 22.47 | 2.05x |
| 64 | 4 | one changed | 44.32 | 22.90 | 1.94x |
| 64 | 4 | resize | 37.63 | 17.06 | 2.21x |
| 64 | 4 | all changed | 40.78 | 17.66 | 2.31x |
| 64 | 32 | unchanged | 250.50 | 110.58 | 2.27x |
| 64 | 32 | one changed | 277.82 | 92.97 | 2.99x |
| 64 | 32 | resize | 205.59 | 44.65 | 4.60x |
| 64 | 32 | all changed | 225.85 | 47.57 | 4.75x |
| 64 | 256 | unchanged | 1833.10 | 849.57 | 2.16x |
| 64 | 256 | one changed | 2040.64 | 1525.71 | 1.34x |
| 64 | 256 | resize | 1469.66 | 414.39 | 3.55x |
| 64 | 256 | all changed | 1678.52 | 838.15 | 2.00x |
| 256 | 0 | unchanged | 15.21 | 9.83 | 1.55x |
| 256 | 1 | unchanged | 22.22 | 15.57 | 1.43x |
| 256 | 1 | one changed | 22.26 | 17.20 | 1.29x |
| 256 | 1 | resize | 22.08 | 14.97 | 1.47x |
| 256 | 4 | unchanged | 46.04 | 20.74 | 2.22x |
| 256 | 4 | one changed | 44.95 | 22.42 | 2.01x |
| 256 | 4 | resize | 38.61 | 21.54 | 1.79x |
| 256 | 4 | all changed | 40.88 | 24.81 | 1.65x |
| 256 | 32 | unchanged | 250.80 | 71.65 | 3.50x |
| 256 | 32 | one changed | 275.33 | 74.45 | 3.70x |
| 256 | 32 | resize | 209.40 | 72.06 | 2.91x |
| 256 | 32 | all changed | 224.38 | 111.43 | 2.01x |
| 256 | 256 | unchanged | 1990.04 | 765.90 | 2.60x |
| 256 | 256 | one changed | 1987.16 | 828.06 | 2.40x |
| 256 | 256 | resize | 1877.93 | 1622.10 | 1.16x |
| 256 | 256 | all changed | 2071.99 | 1395.00 | 1.49x |


| Stride | Passes | Cameras/pass | Mode | Old ns | Native ns | Speedup |
|---:|---:|---:|---|---:|---:|---:|
| 64 | 0 | 0 | unchanged | 9.59 | 8.73 | 1.10x |
| 64 | 1 | 0 | unchanged | 16.67 | 14.00 | 1.19x |
| 64 | 4 | 2 | unchanged | 97.95 | 60.63 | 1.62x |
| 64 | 4 | 2 | one changed | 97.54 | 64.20 | 1.52x |
| 64 | 16 | 8 | unchanged | 1080.27 | 500.00 | 2.16x |
| 64 | 16 | 8 | one changed | 1075.42 | 518.87 | 2.07x |
| 64 | 8 | 32 | unchanged | 1990.59 | 881.83 | 2.26x |
| 64 | 8 | 32 | one changed | 1992.07 | 875.24 | 2.28x |
| 256 | 0 | 0 | unchanged | 9.66 | 8.80 | 1.10x |
| 256 | 1 | 0 | unchanged | 16.66 | 13.83 | 1.20x |
| 256 | 4 | 2 | unchanged | 98.88 | 58.51 | 1.69x |
| 256 | 4 | 2 | one changed | 97.47 | 61.52 | 1.58x |
| 256 | 16 | 8 | unchanged | 1136.79 | 452.85 | 2.51x |
| 256 | 16 | 8 | one changed | 1141.37 | 476.27 | 2.40x |
| 256 | 8 | 32 | unchanged | 2098.38 | 732.12 | 2.87x |
| 256 | 8 | 32 | one changed | 2089.38 | 759.71 | 2.75x |


### Frame comparison

Each fixture has four cameras, N sprites, 3N mesh vertices and N/8
textured mesh instances, with equal frames or a sprite mismatch at the
specified index. 2,000,000 iterations divided by N+1. The assertion
on the comparison result checks first-mismatch record identity before
timing.

| Sprites | Mismatch index | Old ns | Native ns | Speedup |
|---:|---:|---:|---:|---:|
| 0 | none | 40.72 | 39.39 | 1.03x |
| 1 | none | 56.95 | 46.10 | 1.24x |
| 1 | 0 | 37.59 | 30.99 | 1.21x |
| 8 | none | 174.46 | 116.85 | 1.49x |
| 8 | 0 | 37.79 | 31.35 | 1.21x |
| 8 | 4 | 81.10 | 46.06 | 1.76x |
| 8 | 7 | 113.19 | 70.53 | 1.60x |
| 512 | none | 8233.79 | 6108.16 | 1.35x |
| 512 | 0 | 36.99 | 31.66 | 1.17x |
| 512 | 256 | 2696.33 | 1689.84 | 1.60x |
| 512 | 511 | 5248.44 | 3363.62 | 1.56x |
| 4096 | none | 71827.87 | 61882.38 | 1.16x |
| 4096 | 0 | 37.09 | 31.97 | 1.16x |
| 4096 | 2048 | 21454.10 | 15826.43 | 1.36x |
| 4096 | 4095 | 42400.00 | 31940.16 | 1.33x |


### Raw byte-view/copy control

Bytemuck's read-only cast to u8 was already zero-copy. The native
version should not be credited with speeding up that cast. In the
release assembly both implementations resolve to the same symbol:

```asm
new_upload_view:
    movq %rcx, %rax
    shlq $4, %rdx
    retq
old_upload_view = new_upload_view
```

The copy runner is also merged by the compiler, so timing variance
here cannot be attributed to different algorithms. The benchmark
copies arrays of four floats into a reusable byte buffer, 8,000,000/N
iterations. The raw-copy medians are within about 2% and the same
underlying code is executed for both.

| Bytes | Old ns | Native ns | Speedup |
|---:|---:|---:|---:|
| 16 | 4.38 | 4.39 | 1.00x |
| 256 | 8.50 | 8.43 | 1.01x |
| 16384 | 501.70 | 510.00 | 0.98x |
| 131072 | 6492.32 | 6508.50 | 1.00x |


## Validation

- 45 native math/render-core tests including compile-fail layout
  doctests passed. Independent bytemuck fixtures verify the bytes of every
  shared GPU record, matrix slices and scalar/array boundaries. Equality
  tests exercise every byte position for the relevant record sizes, zero
  lengths, short and overlapping SIMD tails, and unaligned data. Frame
  comparison tests cover block boundaries, first-mismatch ordering,
  signed zero and different NaN payloads.
- All 69 non-ignored GL, Vulkan, WGPU and software backend library tests
  passed, including scalar native-endian projection reference checks
  across resize and cache hits, multiple passes, and alignment strides
  of 64, 128, 256 and 512 bytes. Existing shader validation passed.
- The normally ignored WGPU pixel tests passed on the actual Vulkan and
  DirectX devices (58 pixel comparisons per API, including offscreen
  preservation); the native Vulkan mapped-ring test passed. Native GL's
  hidden-window swap failed with OS error 6 and WGPU/OpenGL lacked surface
  readback support. Both identical failures were reproduced with the exact
  baseline GL and WGPU sources + old render-core, so they are not migration
  regressions.
- All 14 focused render-core differential and frame comparison tests
  passed in release on i686 Windows. Cross-target compilation passed
  for i686 and aarch64 Windows, i586, x86-64 and aarch64 Linux,
  x86-64 FreeBSD, x86-64 and aarch64 macOS. The complete Metal backend
  also passed aarch64 macOS cross-check.
- Locked workspace all-targets check passed. All 244 applicable
  architecture tests passed, excluding the two unrelated pre-existing
  notefield assertions documented in the previous migrations. Locked normal
  dependency tree confirms no first-party bytemuck runtime edge.

## Reproduction

Local comparison bundle: `target/bytemuck-ab`. Exact old render-core
snapshot: `old-core`; actual staging function snapshots:
`src/old_projection.rs` and `src/new_projection.rs`. Workload and
differential preflight runner: `src/main.rs`. Raw timings:
`control.csv`, `candidate1.csv`, `candidate2.csv`, `candidate3.csv`,
`final.csv`, `final-empty.csv` and retained `final2.csv`. The old/old
control had the original projection functions on both sides. Empty
offscreen staging was added after the initial final run and optimized
when that additional case exposed overhead; the retained run also
includes all-dirty and raw-copy cases.

```powershell
cargo run --offline --release --manifest-path target/bytemuck-ab/Cargo.toml -- 7
cargo test --offline --locked -p deadlib-math -p deadlib-render-core --features test-util
cargo test --offline --locked -p deadlib-render-backend-gl -p deadlib-render-backend-wgpu -p deadlib-render-backend-vulkan -p deadlib-render-backend-software --lib
cargo check --offline --locked --workspace --all-targets
cargo tree --offline --locked --workspace -i bytemuck -e normal --depth 1
```
