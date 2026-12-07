# Native Unicode text normalization

Baseline `fdde1da04`, unicode-normalization 0.1.26 (Unicode 18.0.0).
Both runtime consumers (fuzzy search and online chart-key normalization)
now use the existing dependency-free `deadlib-text` crate. The old crate
remains in their dev-dependencies for independent comparison and in the
standalone, excluded Unicode table generator; neither participates in
the application's normal build graph. No unsafe code or new runtime crate.

## Implementation

- Search folding uses an 8,816-byte dense canonical ASCII-base table,
  not a decomposition iterator/callback per scalar. Unchanged text
  still borrows the input; non-Latin letters and non-Latin combining
  marks are preserved exactly as before. ASCII query preparation
  fuses whitespace filtering and lowercase, preserving vertical tab
  and all other original whitespace semantics.
- NFKC borrows ASCII or quick-check Yes strings, including already
  normalized non-Latin inputs. For other input, 256-scalar deduplicated
  pages map directly to combining classes, mark categories, quick-check
  flags, full compatibility decompositions, and canonical composition
  pairs. Hangul uses its algorithmic decomposition and composition.
  Stable canonical ordering is performed only for disordered runs;
  ordinary combining runs fit inline, while long runs use a reusable
  spill vector and stable sort. Compositions respect blocking, including
  class-zero compositions and leading marks.
- Chart keys keep the exact bracket-tag handling, Unicode NFKC,
  context-dependent Unicode lowercase (including Greek final sigma),
  and the previous letter/number filter. ASCII pieces bypass Unicode
  work and write directly into the single key buffer; untagged titles
  need no intermediate allocation. Unicode casing still uses the same
  standard library version as before.
- The checked-in tables are reproducible with the pinned, standalone
  `tools/unicode-tablegen` program; no build script or dependency is
  involved. Generated page counts: 109 property, 70 decomposition, 27
  composition; decomposition pool 6,801 scalars and 961 non-Hangul
  composition pairs. Unicode and MIT attribution is retained.

## Performance

Rust 1.100.0, Windows x86-64 MSVC, Intel Xeon E5-2696 v4, release
opt-level 3, fat LTO, static CRT, panic abort. Three interleaved old/old
control pairs were measured before modifying the implementation, then
seven alternating old/native pairs. The harness uses the actual former
and final caller functions rather than an isolated decomposition kernel.
Each fixture is compared for exact output (and title Cow ownership)
before measurement; inputs and outputs are black-boxed. Each batch
includes allocations and destruction. Results below are median
nanoseconds per operation, with reduction computed from the median
paired ratio `100 * (1 - new / old)`.

Fixtures (four representative title/credit pairs each):

- ascii: ordinary English titles, punctuation and bracket tags;
- latin: NFC accented Latin, Vietnamese and accented credits;
- nonlatin: Japanese, Korean, Cyrillic and Greek;
- compat: fullwidth, ligature, circled numeral, halfwidth kana and Hangul;
- marks: reordered/leading/blocked marks and Greek final sigma;
- real: 1,681 local song title/credit pairs from a bounded, spread-out
  sample of installed simfile directories (1,590 ASCII title/credit
  pairs); no private library data is checked in.

Each batch repeats whole fixture sets for approximately 1.5 million
title folds, 650,000 query preparations, or 350,000 chart keys.

| Workload | Old ns | Native ns | Paired reduction | Faster pairs |
|---|---:|---:|---:|---:|
| fold-ascii | 7.70 | 7.69 | -1.96% | 3/7 |
| query-ascii | 162.53 | 48.39 | +72.03% | 7/7 |
| key-ascii | 1576.69 | 185.67 | +87.66% | 7/7 |
| fold-latin | 104.63 | 87.29 | +16.57% | 7/7 |
| query-latin | 82.19 | 65.18 | +24.81% | 7/7 |
| key-latin | 1562.72 | 600.46 | +62.11% | 7/7 |
| fold-nonlatin | 34.18 | 19.66 | +40.04% | 7/7 |
| query-nonlatin | 178.86 | 159.05 | +16.82% | 7/7 |
| key-nonlatin | 2070.18 | 1038.30 | +49.01% | 7/7 |
| fold-compat | 57.08 | 39.39 | +28.93% | 7/7 |
| query-compat | 181.68 | 169.52 | +6.88% | 7/7 |
| key-compat | 1527.32 | 862.65 | +43.74% | 7/7 |
| fold-marks | 55.23 | 50.62 | +9.85% | 7/7 |
| query-marks | 69.42 | 61.55 | +11.27% | 7/7 |
| key-marks | 1234.30 | 914.16 | +27.23% | 7/7 |
| fold-real | 15.93 | 14.90 | +6.78% | 7/7 |
| query-real | 174.27 | 83.69 | +52.43% | 7/7 |
| key-real | 1241.04 | 250.94 | +79.72% | 7/7 |

Old/old paired reductions ranged from -2.79% to +5.41%. The all-ASCII
title-fold fast path is identical to the previous implementation; its
-1.96% paired movement is within control noise (not a measured
improvement). Every other workload improved in all seven pairs.
For actual song data, title folding, query preparation and complete
chart keys improve 6.78%, 52.43% and 79.72%, respectively. No claim
is made about frame rate or network latency.

## Correctness and coverage

- Exhaustive comparison of all 1,112,064 valid Unicode scalar values:
  ASCII base, mark status, canonical combining class and NFKC, including
  each scalar's canonical and compatibility decompositions.
- All 961 non-Hangul canonical composition pairs, blocked compositions,
  algorithmic Hangul via the exhaustive scalar test, 8,192 seeded mixed
  sequences, and leading/reversed/long combining runs through 4,096 marks.
- Direct comparison of production search and chart key outputs over
  all valid scalars in mixed UTF-8 batches, plus ASCII controls,
  nested/unmatched tags, casing, circled letters, emoji and decomposed
  input. Query flags and borrowed/owned title-fold behavior are checked.
- The locked workspace normal dependency tree contains no
  unicode-normalization; the complete deadlib-text tree is empty.
  A source/manifest architecture test prevents reintroducing the old
  crate into either production consumer. The workspace lockfile's only
  reverse consumers are those two dev-dependency declarations.
- All 848 consuming-crate tests passed (one ignored). Locked workspace
  all-targets compilation passed. The native crate also checked for
  x86-64 Linux/FreeBSD/bare metal, aarch64 Linux/macOS/Windows, and
  i686 Windows.
- 241 architecture tests passed. Two unrelated notefield tests fail
  identically with the baseline HEAD test source: the stale twox-hash
  manifest assertion and the Simply Love compositor request-boundary
  assertion. They are left unchanged.

## Reproduction

Local comparison bundle: `target/unicode-ab`. Exact caller snapshots
are `src/old_fuzzy.rs`, `src/new_fuzzy.rs`, `src/old_dates.rs` and
`src/new_dates.rs`. The fixture runner is `src/main.rs`; the local
real-song sample is `corpus.tsv`. Raw samples are `control.csv` and
`candidate.csv`.

```powershell
cargo run --offline --release --manifest-path target/unicode-ab/Cargo.toml --bin unicode-ab -- 7
cargo test --offline --locked -p deadlib-text -p deadsync-simfile -p deadsync-online --lib --tests
cargo tree --offline --locked --workspace -e normal
```
