# Retire the bincode procedural derive crate

Baseline: `c8cf5ebf65` (the native paced Vulkan commit). This is a
source-level migration within DeadSync, not a cache format or version change.

## Contract and implementation

The former `deadlib-bincode-derive` was a build-time procedural macro
containing a vendored Virtue Rust parser and source generator. It had no
runtime role. Retiring it must not replace fast compiled serializers with
a reflection-driven or dynamically dispatched codec.

- Keep the existing dependency-free binary codec and its optimized primitive,
  slice, collection and reusable-allocation paths.
- Declare the 62 persistence schema types in the five consumer crates
  using `wire_struct!`, `wire_unit_enum!` and `wire_enum!` in the codec
  itself. Field order, ordinal tags, fixed/variable integer configurations,
  borrowed lifetimes, decode context and errors are preserved.
- Encode fieldless enum tags by directly casting the contiguous discriminant,
  with a single-byte encode in variable-integer mode when all tags fit the
  one-byte representation. Compile-time assertions guard contiguous tags.
  Decode still reads the original u32 representation, including noncanonical
  encodings and errors. Use ordinary straight-line field codecs with inline
  hints, not an interpreter or a run-time field table.
- No dependency, build script, procedural macro, generated expansion file or
  unsafe code is needed by the new schema macros. The complete normal/build
  dependency closure of `deadlib-bincode` is just the crate itself.

## Release measurement

Intel Xeon E5-2696 v4, Windows x86-64 MSVC, Rust 1.100.0
(`0ef1bc386`), static CRT, optimization level 3, fat LTO, aborting panic.
Both executables pin the benchmark thread to logical CPU 8. Setup and
correctness comparisons are outside the timed loops. Seven alternating
baseline/candidate pairs for the note and mixed-cache benchmarks; nine
alternating pairs in the separate-executable-layout investigation below.
Positive percentages are paired median elapsed-time reductions, not the
ratio of the two independent medians.

### Hot record codec

Each operation encodes or decodes 131,072 actual `CachedNoteType` or
`CachedParsedNote` values. The deterministic distribution includes all six
note types, variable-width row indices, and optional hold/roll tail indices.
Byte-for-byte output and every decoded record field are checked against the
baseline. Allocating decodes and reused destination capacity are timed
separately.

| Operation | Old / new (us) | Reduction |
| --- | ---: | ---: |
| Note tags encode, reused output | 1124.029 / 110.489 | 90.02% |
| Note tags decode | 1141.676 / 318.874 | 72.41% |
| Note tags decode, reused output | 1110.538 / 325.252 | 71.95% |
| Parsed notes encode, reused output | 1937.658 / 827.264 | 57.31% |
| Parsed notes decode | 2789.131 / 2162.610 | 23.09% |
| Parsed notes decode, reused output | 2183.435 / 1625.690 | 29.03% |

We rejected the first schema implementation without inline hints: it saved
tag-dispatch work but regressed note-record decode and complete song
encoding in the mixed harness. Inline hints and direct one-byte tag encoding
were measured separately. A forced no-inline boundary on the general
allocating encoder did not resolve the layout effect and was not retained.

### Whole-song wire compatibility and timing

Three generated valid simfiles are parsed through the production parser:
short (one chart, 32 measures), pack (four charts, 128 measures), dense
(three charts, 768 measures). All baseline-to-candidate comparisons check
the complete serialized song, actual indexed cache file bytes, and decoded
metadata/gameplay data, not just encoded length.

The separate baseline and candidate mixed workload executables repeat the
medium-sized full-song encode layout effect previously documented in
[the simfile cache pass](2026-12-06-simfile-native-cache.md): 56.642 vs
112.198 us, a 99.17% paired increase in elapsed time. This is a test-only
encoding of the entire owned `SerializableSongData`, which is not the
production indexed cache representation. It is not silently discarded.
To distinguish code layout from codec work, the exact prior crate sources
were extracted from Git, built alongside the new crates under different
package names, and both implementations were timed in one optimized
executable, without the filesystem workload. The result was reproduced
with a second executable layout that adds whole-song decoding.

| Operation | Short | Pack | Dense |
| --- | ---: | ---: | ---: |
| Allocating encode | +1.53% | +3.92% | +3.77% |
| Encoded size | -0.22% | +0.45% | -0.14% |
| Reused encode | +3.22% | +3.63% | +0.10% |
| Allocating decode | -0.54% | +1.41% | -2.04% |

The controlled allocating encoding pass did not reproduce the large
medium-song regression. Entire-song decode is approximately at parity;
small differences vary with executable layout. Neither the general
allocating codec nor its size prepass was changed.

### Production cache operations

A separate same-executable comparison runs the actual indexed cache
writer, metadata reader and all requested gameplay charts, against the
same file path. Freshness is checked in the correctness gate, then
disabled in the timed reads as in the previous performance pass. Nine
alternating pairs:

| Operation | Short | Pack | Dense |
| --- | ---: | ---: | ---: |
| Write (filesystem included) | +0.96% | -3.84% | +0.70% |
| Metadata | +2.55% | +2.65% | +2.40% |
| All chart gameplay | +0.99% | +1.12% | +4.12% |

In this layout, all production read workloads have positive paired
medians, with the dense gameplay improvement present in every pair. Writes are dominated
by Windows filesystem and directory-hash work: per-pair short write
differences ranged from -35.1% to +30.6%, and pack from -20.5% to +6.2%.
A follow-up instruments thread CPU cycles with QueryThreadCycleTime and
adds a same-implementation (old/old) write control. Seven alternating
pairs, different executable layout:

| Write workload | Old/old wall | Old/new wall | Old/old cycles | Old/new cycles |
| --- | ---: | ---: | ---: | ---: |
| Short | -7.38% | +7.47% | -0.72% | +1.46% |
| Pack | -1.45% | +0.23% | +0.73% | -1.31% |
| Dense | +0.87% | -0.07% | -0.00% | -1.72% |

The old/old control alone shows short wall differences ranging from
-37.9% to +33.5%. The pack write regression from the nine-pair test
does not repeat. CPU cycles are close to parity (within 2%).
The instrumented executable showed wall-time changes of -3.77/-3.99/
-2.26% for metadata and -1.35/+2.77/+4.65% for gameplay
(short/pack/dense); the small metadata improvement in the first
layout therefore is not a repeatable win. Dense gameplay improves
in both layouts. The primary repeatable gains are the hot record
codec and dense gameplay cache reads; file writes and small read
cases are approximately at parity. This is not a claim that every
cache operation or whole-game frame is faster.

## Reproduction

Saved artifacts are under `target/bincode-derive-ab/`: the exact baseline
executables, generated simfile fixtures, reference encoded bytes, native
cache bytes and decoded data, `Cargo.toml` and `src/`, `compare.py`,
`compare-v3.txt`, alternative candidates, and raw timing samples. The
isolated manifest, source, and prior crate snapshot are under
`isolated/`; the in-memory and real cache results are
`isolated-v3.csv`, `isolated-final.csv`, `isolated-cache.csv`,
`cache-write-control.csv`, and `cache-cycles.csv`.
From the workspace root, the isolated build uses:

```powershell
cargo build --manifest-path target/bincode-derive-ab/isolated/Cargo.toml --locked --offline --release --target-dir target/bincode-derive-ab/build --bins -j4
target/bincode-derive-ab/build/release/bincode-mixed-layout-check.exe
target/bincode-derive-ab/build/release/cache.exe control
target/bincode-derive-ab/build/release/cache.exe
```

The baseline snapshot's package renames permit two versions to coexist for
measurement only; no baseline crate or private harness dependency was
added to the workspace.

## Build-time cost

Before removing the derive crate, warm the exact five-consumer
dependency closure. Disable incremental compilation and touch one
source file in each consumer to cause all five to be checked. Four
samples on each revision, without competing benchmarks or builds:

| Old (seconds) | New (seconds) |
| ---: | ---: |
| 6.422 | 6.161 |
| 6.334 | 6.173 |
| 6.372 | 6.510 |
| 6.336 | 6.320 |
| **6.354 median** | **6.246 median** |

Median warm wall time fell by 1.7%. This is a modest
difference, not a large measured build-speed win; cold builds also
no longer have to compile the old macro crate. The build check used:

```powershell
$env:CARGO_INCREMENTAL = '0'
cargo check --locked --offline --profile local -p deadsync-simfile -p deadsync-score -p deadsync-noteskin -p deadsync-profile -p deadsync-audio-replaygain -j4
```

The touched files were simfile/cache.rs, score/lib.rs, noteskin/actor.rs,
profile/lib.rs, and audio-replaygain/cache.rs (each under its crate's
src/ directory). The saved sample files are `check-baseline.csv`
and `check-candidate.csv`, with per-run Cargo logs.

## Validation

- All 81 codec unit/integration tests and 23 doctests passed, including
  the upstream bincode 2.0.1 golden fixture and new fixed/variable,
  little/big endian, owned/borrowed and malformed variant tests.
- All 1,132 consumer tests passed across the five crates (17 ReplayGain,
  321 noteskin, 243 profile, 266 score, 285 simfile). The first concurrent
  profile run exited with Windows status 0xc0000409; the same test binary
  passed all 243 tests on a serial rerun. Score and simfile also passed
  serially.
- All three benchmark song cache files, complete wire encodings and
  decoded summaries match their baseline, as do the note record bytes.
- Locked offline `cargo check --profile local --bin deadsync` passed.
- Both targeted architecture tests passed, including the new no-proc-macro
  and no-dependency guard. The locked `cargo tree -p deadlib-bincode -e all`
  resolves only the codec itself.
