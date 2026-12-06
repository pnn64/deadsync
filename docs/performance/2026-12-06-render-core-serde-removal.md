# Render-core legacy Serde removal

Baseline `e47055575b642cca0d3bc535b295b1d8d8a15f61`. The remaining
Serde derives in deadlib-render-core were on MeshVertex,
TexturedMeshVertex, SpriteInstanceRaw, CullMode and
TexturedMeshInstanceRaw. No first-party renderer, capture, example
or test consumer requires those traits. Rendering transports these
records as native GPU upload data, and frame comparisons operate on
the actual records. Remove all five unused derive pairs and their
five Serde default attributes rather than introduce a replacement
serialization API with no caller.

All production source is byte-identical after accounting for removal
of the attributes. Fields, layout, Rust defaults, enum discriminants,
bytemuck Pod/Zeroable and rendering calculations remain unchanged.
New backend-independent layout tests lock the sizes and offsets of all
four GPU upload types and the culling discriminants.

## Build performance

Seven warm-dependency runs of:
```powershell
$env:CARGO_INCREMENTAL = '0'
cargo check --offline --locked -p deadlib-render-core --features test-util
```
Only the crate's lib.rs modification time was refreshed before each
run. Median wall-clock seconds: previous 1.255, native 1.126 (10.3%
reduction). These are crate check timings, not whole-workspace build
or render-frame timings.

## Runtime parity

Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO, Intel Xeon
E5-2696 v4, logical CPU 8. The same release harness calls the actual
textured geometry resolution and material UV mapper before and after
removal. It prewarms upload scratch and tests retained, mixed/missed
and transient geometry including the three vertex storage variants.
Material workloads map 512 vertices per sample with authored UVs,
sphere-map UVs, and mixed generation flags. Record construction,
geometry fixture setup, and snapshot comparison are outside timing;
UV mapper preparation is included. The raw GPU record bytes,
resolved source ranges and uploaded geometry, and all UV result
bytes are compared exactly against the old build on every run.
Neither GPU execution nor a full rendered frame is measured.

Nine alternating old/old pairs establish control, followed by two
trials of nine alternating old/new pairs. Positive percentages
represent reduced elapsed time. Second-trial medians (ns per call
or per 512-vertex mapping):

| Workload | Previous / native (ns) | Old/old paired median | Native paired median trials 1/2 |
| --- | ---: | ---: | ---: |
| cached-small | 28.83 / 26.21 | -13.8% | +0.6% / +3.2% |
| cached-large | 318.67 / 335.44 | -0.4% | +4.6% / -1.2% |
| mixed | 2053.53 / 2061.33 | -2.3% | +1.2% / -3.4% |
| transient | 54819.80 / 54671.28 | +0.2% | +2.5% / -0.1% |
| uv-direct | 4210.88 / 4379.55 | +2.5% | +0.6% / -1.7% |
| uv-sphere | 30108.46 / 30208.20 | +0.8% | +3.1% / +0.1% |
| uv-mixed | 23772.36 / 23763.12 | -2.8% | +1.9% / +0.8% |

No repeatable runtime regression or substantial improvement is
established in the unchanged renderer operations. The benefit here
is removing an unused dependency and reducing compiler work; it
would be misleading to claim a frame-rate gain from deleting unused
serialization traits.

Saved executable/harness, raw snapshot and samples:
`target/render-core-serde-ab`, including `baseline.bin`,
`control.csv`, `candidate-1.csv`, `candidate-2.csv`,
`check-baseline.txt` and `check-candidate.txt`.

## Validation

- All 35 render-core tests passed with test-util enabled (including
  frame comparison, geometry resolution, sphere mapping and the new
  upload-layout checks).
- The reference output in all 54 optimized benchmark executions
  (old/old and old/new pairs) was byte-identical.
- Four targeted architecture tests passed. The new workspace guard
  checks first-party runtime and build manifests rather than removing
  independent dev-only Serde reference tests.
- Cargo metadata for all 90 workspace packages confirms no direct
  non-dev dependency on serde, serde_json, serde_core or serde_derive.
  The isolated render-core normal tree no longer contains Serde.
  On the measured Windows build the remaining application normal
  transitives are serde through null-or-die-core and serde_json
  through rssp; the independent dev/reference graphs are intentionally
  preserved.
- Locked offline workspace checking with all targets (including test
  harnesses and examples) passed: `cargo check --offline --locked
  --workspace --all-targets`.
