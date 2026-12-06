# Native Fx hash tables and batched spline fingerprints

Baseline `b7d196d00186deef2e558dfe01345a4ed2228e84`, rustc-hash
2.1.3. All 15 first-party consumers migrate to the existing `deadlib-hash`
crate. It has no production or development dependencies, preserves its
`no_std` default, and exposes standard map/set aliases through the optional
`std` feature. No table implementation, hash seed, key representation,
byte order, collision policy or persistent fingerprint changes. The existing
XXH64 API and implementation are unchanged. The compatible Fx core is
adapted from the MIT-licensed upstream implementation; the license is
retained in the crate. It remains a deterministic non-cryptographic hash,
not an adversarial-input-resistant replacement for randomized hash tables.

The generic hash algorithm was already optimized. Three candidate byte
kernels experimented with explicit unaligned loads, multiple size classes,
and paired-block iteration. Although some individual hash/path benchmarks
improved, the file-name map slowed down by approximately 9-14% in paired
throughput comparisons. Those candidates were rejected. The retained
integer and byte operations use the same arithmetic and branch structure.
With release fat LTO on the measured machine, LLVM merged independent
old and new wrappers, emitting `old_bytes = new_bytes` and
`old_num = new_num` in the assembly (`codegen.s`).

The additional production speedup is in Lua song column spline interning.
Previously each coefficient word performed a serial `(h + word) * K`
update. Processing four contiguous float bit-patterns at once expands the
same polynomial to `(h + a)*K^4 + b*K^3 + c*K^2 + d*K`, modulo the native
word size. The independent multiplications shorten the dependency chain.
The dense shape and per-axis page hash sites now pass their flattened
slices to `write_f32_bits`. All bit patterns, including signed zero and
NaN payloads, and the scalar tails are preserved. Full-value equality
checks, Arc ownership, page selection, retention budgets and collision
handling are unchanged. No unsafe code or new CPU feature requirement.

## Performance

Windows x86-64 MSVC, Intel Xeon E5-2696 v4, Rust 1.100.0, LLVM 23.1.5,
release opt-level 3, fat LTO, static CRT, panic abort. The scratch Cargo
harness compares the actual rustc-hash 2.1.3 crate to the native workspace
crate. Old/old control has five alternating pairs; the two retained trials
have seven alternating pairs each. All timings use identical input and
observable output checksums. Positive reduction means less elapsed time;
reductions are medians of individual paired ratios, while elapsed values
are separate medians from trial 2. Ordinary operations are expected to be
performance-neutral, not universally faster.

Generic workloads use the actual 1,492 asset paths, file names, full path
strings, 2,105 Lua/INI/XML byte chunks of up to 511 bytes, 2,048 integer
keys and derived compound keys. Map workloads include insert/lookup/clear
or prepopulated reversed lookups; all use standard HashMap and identical
keys/values. This measures actual hashing/table operations, not frame rate.

| Workload | Old ms | Native ms | Old/old control | Trial 1 reduction | Trial 2 reduction |
|---|---:|---:|---:|---:|---:|
| integer-hash | 30.091 | 30.518 | -0.9% | -0.5% | -1.4% |
| composite-hash | 47.458 | 47.227 | +2.4% | -0.9% | -0.3% |
| file-name-hash | 81.369 | 82.358 | -6.7% | -0.2% | -2.1% |
| asset-key-hash | 103.348 | 103.932 | +5.6% | -1.2% | -0.9% |
| path-hash | 398.663 | 399.209 | +4.3% | +0.9% | -0.8% |
| long-bytes | 34.168 | 34.740 | -0.9% | +1.8% | -3.2% |
| short-bytes | 66.939 | 67.408 | +1.4% | -0.0% | +2.8% |
| integer-map | 72.586 | 72.849 | -1.5% | -0.4% | -0.8% |
| file-name-map | 175.228 | 175.691 | +5.9% | +0.2% | -0.7% |
| asset-key-lookup | 184.545 | 183.816 | +3.9% | -1.3% | +0.8% |
| path-map | 478.709 | 475.471 | -2.0% | +0.6% | +0.7% |

Generic operations show no repeatable substantial slowdown; the small
variation is consistent with the unchanged operations and codegen.
For the spline workloads, `spline-N` measures hashing 48 arrays of N
points (12 f32 values per point); `intern-N` measures the actual old and
new `SplineStorage::intern` routines extracted from their source along
with the same real coefficient and SmallVec types, including Arc allocation,
shape/page maps, equality checks, page conversion and retention bookkeeping.
`intern-shared-N` reuses four distinct shapes across the 48 inputs to test
repeat deduplication. Deterministic synthetic coefficient arrays cover
4 to 1,024 points. These are operation-level end-to-end workloads, not a
claim about whole-song load time or frame rate.

| Workload | Old ms | Native ms | Old/old control | Trial 1 reduction | Trial 2 reduction |
|---|---:|---:|---:|---:|---:|
| spline-4 | 75.358 | 24.978 | n/a | +67.0% | +66.7% |
| intern-4 | 104.435 | 87.592 | n/a | +17.8% | +17.4% |
| intern-shared-4 | 162.523 | 140.922 | n/a | +10.4% | +12.2% |
| spline-16 | 80.168 | 24.418 | n/a | +67.4% | +69.3% |
| intern-16 | 73.176 | 58.218 | n/a | +21.8% | +20.9% |
| intern-shared-16 | 105.474 | 88.584 | n/a | +14.0% | +15.8% |
| spline-64 | 84.998 | 26.973 | n/a | +68.0% | +68.2% |
| intern-64 | 108.331 | 74.112 | n/a | +31.5% | +31.1% |
| intern-shared-64 | 106.931 | 87.853 | n/a | +17.5% | +17.8% |
| spline-256 | 84.454 | 26.712 | n/a | +67.7% | +68.9% |
| intern-256 | 94.573 | 68.752 | n/a | +31.7% | +31.2% |
| intern-shared-256 | 91.567 | 74.612 | n/a | +17.8% | +20.2% |
| spline-1024 | 73.402 | 22.691 | n/a | +68.2% | +69.3% |
| intern-1024 | 155.156 | 123.458 | n/a | +19.1% | +19.5% |
| intern-shared-1024 | 83.857 | 67.656 | n/a | +17.1% | +19.2% |

The hot fingerprint operation takes approximately one third of its previous
time, and the full interning operation saves 10-32% across both trials.
The retained implementation therefore accelerates a real existing caller
without changing standard map/hash semantics or the generic arithmetic.

## Reproduction and scope

Saved scratch harness and independent old reference in
`target/rustc-hash-ab` (`Cargo.toml`, `src/main.rs`, `src/old_intern.rs`,
`src/new_intern.rs`, `src/bin/parity.rs`, `src/bin/golden.rs`,
`src/bin/codegen.rs`, `candidate-1.rs` through `candidate-3.rs`,
`control.csv`, `candidate-1.csv` through `candidate-4.csv`,
`retained-1.csv`, `retained-2.csv`, `codegen.s`). From the repository root:

```powershell
cargo build --offline --release --manifest-path target/rustc-hash-ab/Cargo.toml --bin rustc-hash-ab
& target/rustc-hash-ab/target/release/rustc-hash-ab.exe 7
cargo run --offline --release --manifest-path target/rustc-hash-ab/Cargo.toml --bin parity
cargo run --offline --release --target i686-pc-windows-msvc --manifest-path target/rustc-hash-ab/Cargo.toml --bin parity
```

The old upstream reference is used in that isolated comparison harness;
no direct runtime or development dependencies on rustc-hash remain in the
workspace. The lockfile retains rustc-hash **1.1.0** through naga,
naga-types and wgpu-core, and **2.1.3** through askama_derive and
askama_parser. Replacing third-party internals or altering their versioned
hash algorithms would exceed the scope of this refactor.

## Correctness

- Independent differential comparison against 2.1.3: 1,168,827 exact
  hash comparisons on each of x86-64 and i686 Windows MSVC. Includes
  unaligned raw byte lengths 0-4,096, multiple write boundaries, seeded
  histories, every integer method, strings/paths, arbitrary float bit
  patterns, and exact map/set iteration order, capacity, insert/remove
  results and contents.
- Permanent dependency-free regression tests include upstream golden
  integer and byte digests, seeded byte stream aggregates (32/64-bit),
  batched versus scalar float bit hashing, and map/set behavior.
- `cargo check --offline --workspace --all-targets` passed. The native
  dependency-boundary test passed; the root and all first-party manifests
  and lockfile dependency lists contain no rustc-hash edges.
- All eight deadlib-hash tests passed on x86-64 and i686 Windows with
  `std`, and all seven passed on x86-64 without `std` (Fx and XXH64).
- Cross-target compile checks passed for x86-64 Linux, aarch64 macOS,
  aarch64 Windows, and x86-64 FreeBSD, plus a freestanding no_std build
  for x86_64-unknown-none. Runtime/performance results are scoped to
  the tested Windows machine.
- All 60 `deadsync-song-lua` library tests passed, including the actual
  spline page-sharing, bit-exact coefficient and retention-budget tests.
