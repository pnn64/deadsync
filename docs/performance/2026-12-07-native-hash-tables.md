# Native dense hash tables

Baseline commit `30b02211f`, hashbrown 0.17.2. Migrate all four first-party
runtime consumers (import, score, SMX and shell) to
`deadlib-collection::{HashMap, HashSet, Equivalent}` and
`deadlib-hash` hash builders. Both existing native crates have zero
normal/build dependencies; the table itself is generic over the standard
`BuildHasher` trait and never depends on the hash crate. Hashbrown is
retained as a dev-only differential reference in deadlib-collection and
the excluded JSON-reference tool.

## Dependency scope

There are no direct first-party runtime hashbrown dependencies after the
migration. The locked graph still contains 0.17.2 via wgpu/naga/indexmap,
0.16.1 via gpu-allocator, and 0.14.5 via dashmap/btleplug. These
third-party owners and their internal collection implementations are
unchanged. Removing them requires separately replacing or refactoring the
owning dependencies.

## Representation and behavior

- Dense `Vec<Record<K,V>>` holds live records and cached 32-bit hashes,
  and `Vec<u64>` holds the linear-probe index (one-based record index in
  the low 32 bits, hash in the high 32 bits; zero is empty). The index
  grows at 75% load; resizing redistributes cached hashes without
  rehashing keys. Removal swap-removes the dense record, repairs its
  moved index and backward-shifts the cluster. No tombstones.
- Iteration, clone, extract-if and consuming sort walk live records.
  Composite `Equivalent` probes never allocate. Borrowed entry/set
  insertion constructs owned keys on a miss and probes only once.
  Existing replacement of values (keeping the owned key), drops,
  lazy extraction, equality, unordered iteration, and map/set semantics
  are preserved. Key hash/equality consistency remains the caller's
  contract. Unspecified map order can change; persisted JSON object
  contents and sorted profile score output are unchanged.
- The seeded Fx variant uses a standard-library randomized per-table
  seed and the existing Fx byte-hashing core with randomized lanes.
  It preserves randomization, not specific hash values or bucket
  order. It is non-cryptographic, like the previous default builder.
  The exact deterministic Fx API/hash output remains unchanged.
- Resolver hashes eight ASCII-case-folded bytes at a time with a
  carry-isolated word range test. Original ASCII-only case folding,
  string boundaries, borrowed catalog keys and alias behavior remain.
  Immutable resolver/GIF indices reserve lookup headroom independently
  of their dense record storage. Texture sets reserve extra index space
  and return the borrowed-insertion decision directly.
- ITL updates use one borrowed entry probe including misses. Score
  aggregation sorts live borrowed hash records before cloning the
  chart IDs, freeing the probe index first. Profile JSON is decoded
  directly into the native tables, not through another map.
- Unlike a sparse Swiss table, this layout pays an 8-byte slot and a
  cached hash per record, and may allocate two vectors. It avoids
  reserving key/value storage for every vacant bucket. Extra index
  headroom is deliberately used in the read-heavy registries; this
  is a speed/memory tradeoff, not a universal memory-reduction claim.
  The compact index accepts at most 2^30 entries/index capacity.
  Unchecked reads are limited to masked slots and live dense records;
  metadata operations preserve those invariants without invoking
  user Hash/Eq or drop callbacks while the index is inconsistent.

## Performance

Rust 1.100.0, Windows x86-64 MSVC, Intel Xeon E5-2696 v4, release
opt-level 3, fat LTO, static CRT, panic abort. Three interleaved old/old
control pairs were collected before implementing the native table.
Five alternating old/final pairs were measured after tuning. Timed
inputs and results are black-boxed; batch checksums must match.
The resolver uses snapshots of the actual owned/borrowed keys and
case-insensitive hashing. Both JSON workloads use the exact former
and new ITL wire codecs. Cache, GIF, texture and merge workloads use
the production key shapes, borrowed probes, value operations, cache
lifecycles and output sorting, with deterministic representative score
values (not network traffic or a whole-frame benchmark).

- resolver: 1,813 actual pack/folder pairs from installed simfiles,
  20% misses and ASCII case variations. 350 full index builds or 350
  passes through the associated query set per batch (lookup includes
  one index build).
- ITL and leaderboard: 64, 1,024 and 8,192 composite keys with 25%
  additional missing probes; approximately one million hit/miss
  probes per batch, with initial construction included. Update/clone
  includes building, deleting one fifth, updating hits and a full
  snapshot clone. Invalidation includes constructing and extracting
  a matching chart. Approximately 220,000 entries per batch.
- merge: three overlapping score sources with borrowed 16-byte chart
  hash keys, best-score aggregation, owned result and deterministic
  sort (approximately 220,000 entries per source per batch).
- texture set: 1,042 actual asset path names sampled at 64/512 entries,
  then four passes through each workload (three mostly duplicate passes).
- GIF: the same path distribution stresses long pack/name strings
  at 64/512 entries; real registry-shaped probes use pack/role pairs
  from the 24 distinct installed GIF pack/role identities (12 entries
  and scaled 512-entry pack set), with 25% additional misses.
- ITL JSON: 128/1,024 score records, real folder names, representative
  score fields, unlock maps; parse and encode including allocations
  and destruction, approximately 30,000 records per batch.

Median elapsed milliseconds per batch (both paths use identical repeats);
paired reduction is `100 * median(1 - native / old)`.

| Workload | Old ms | Native ms | Paired reduction | Faster pairs |
|---|---:|---:|---:|---:|
| resolver-build | 47.66 | 33.29 | +36.23% | 4/5 |
| resolver-lookup | 68.97 | 51.77 | +24.98% | 5/5 |
| itl-lookup-64 | 22.61 | 17.01 | +25.29% | 5/5 |
| board-lookup-64 | 34.34 | 21.19 | +38.41% | 5/5 |
| itl-update-clone-64 | 74.39 | 73.93 | +0.73% | 4/5 |
| board-invalidate-64 | 55.68 | 54.09 | +3.66% | 3/5 |
| merge-64 | 46.11 | 45.60 | +1.00% | 4/5 |
| itl-lookup-1024 | 30.95 | 22.75 | +26.80% | 5/5 |
| board-lookup-1024 | 56.49 | 30.75 | +45.96% | 5/5 |
| itl-update-clone-1024 | 92.74 | 84.41 | +8.96% | 5/5 |
| board-invalidate-1024 | 71.70 | 58.73 | +19.79% | 5/5 |
| merge-1024 | 60.50 | 58.75 | +4.45% | 5/5 |
| itl-lookup-8192 | 48.68 | 36.78 | +24.33% | 5/5 |
| board-lookup-8192 | 69.12 | 43.04 | +37.28% | 5/5 |
| itl-update-clone-8192 | 146.17 | 90.73 | +37.45% | 5/5 |
| board-invalidate-8192 | 117.03 | 71.87 | +38.74% | 5/5 |
| merge-8192 | 105.45 | 80.89 | +23.16% | 5/5 |
| gif-64 | 62.76 | 54.90 | +11.72% | 5/5 |
| prewarm-64 | 79.50 | 70.33 | +11.27% | 5/5 |
| gif-512 | 105.30 | 103.16 | +2.18% | 5/5 |
| prewarm-512 | 104.80 | 98.02 | +6.10% | 5/5 |
| gif-registry-12 | 38.71 | 34.89 | +10.52% | 5/5 |
| gif-registry-512 | 40.26 | 38.31 | +5.39% | 5/5 |
| json-roundtrip-128 | 77.58 | 75.22 | +2.13% | 5/5 |
| json-roundtrip-1024 | 78.47 | 73.24 | +6.72% | 5/5 |

Every median paired result improved. The old/old control reductions span
-3.98% to +1.94%; improvements of a few percent (especially the smallest
ITL update/merge and the 512-long-path GIF stress case) should be treated
as parity/near-noise, not large wins. The intended frequent cache probes,
resolver build/lookup, large cache snapshots/invalidation, large
merges, actual GIF-shaped probes and texture-set workloads improve.
The earlier standard-library HashSet alternative and intermediate
dense-map layouts with slower cases were not retained. No claim is
made about universal hash table performance or overall frame rate.

A separate seven-pair regression check compared the exact previous
deterministic Fx source against the current builder (asset paths, short
paths, and byte lengths 1?256, two million hashes per batch). Every hash
matched, and paired elapsed changes were +0.96%, -0.83%, and -0.70%
respectively, within ordinary measurement noise. Sharing the seeded
byte-hashing core does not measurably regress the former deterministic
path.

## Validation

- 452 tests passed across deadlib-collection, deadlib-hash,
  deadsync-import, deadsync-score and deadsync-smx; all three shell
  prewarm tests passed. Six isolated JSON-reference score-persistence
  tests passed, comparing decoded schema and wire contents with the
  former serde/hashbrown representation.
- New differential tests execute 162,000 scripted randomized operations
  against hashbrown, including deliberately colliding keys, growth
  and wraparound deletion; compare all live contents, value updates,
  clone, reserve, extraction, retention, and sorted consumption. They
  check borrowed composite keys, lazy key creation, drop/panic behavior,
  zero-sized values and a 100,000-entry dense sort. All seven hash-map
  tests passed on both x86-64 and i686 Windows. Four focused allocation,
  borrow, extraction and panic/drop tests passed under Miri.
- The deterministic Fx golden tests passed. The resolver's packed
  ASCII transform was tested for every byte in every lane.
- Locked workspace all-targets compilation passed. Both dependency-free
  crates checked for x86-64 Linux/FreeBSD, aarch64 Linux/macOS/Windows
  and i686 Windows; the no-std freestanding x86_64-unknown-none build
  also passed.
- The first-party dependency architecture guard passed, as did the
  other 241 architecture tests. Two known pre-existing notefield
  assertions, confirmed against the baseline in the preceding Unicode
  migration, are unchanged and excluded from this run.
- The locked reverse normal dependency tree lists only third-party
  callers of hashbrown; both native crates have empty runtime graphs.

## Reproduction

Local comparison bundle: `target/hashbrown-ab`. Exact key/codec snapshots
are in `src/old_keys.rs`, `src/new_keys.rs`, `src/old_wire.rs` and
`src/new_wire.rs`; workload runner is `src/main.rs` and
`src/workload.rs`. Local inputs: `songs.tsv`, `textures.txt`, `gifs.txt`.
Raw results: `control.csv`, `candidate1.csv` through `candidate5.csv`.
Only the final candidate5 results are accepted. The independent
deterministic-Fx comparison is in `fx-regression.csv`, with the former
source in `src/previous_fx.rs` and runner in `src/bin/fx_regression.rs`.

```powershell
cargo run --offline --release --manifest-path target/hashbrown-ab/Cargo.toml --bin hashbrown-ab -- 5
cargo run --offline --release --manifest-path target/hashbrown-ab/Cargo.toml --bin fx_regression
cargo test --offline --locked -p deadlib-collection -p deadlib-hash --features deadlib-hash/std
cargo test --offline --locked -p deadsync-import -p deadsync-score -p deadsync-smx --lib --tests
cargo test --offline --locked --manifest-path tools/json-reference/Cargo.toml --features score-schemas --test score_persistence
cargo tree --offline --locked --workspace -i hashbrown@0.17.2 -e normal --depth 1
```
