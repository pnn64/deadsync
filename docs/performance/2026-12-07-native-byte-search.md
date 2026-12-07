# Native byte scanning

Baseline `6f0f6c986`, memchr 2.8.3. All nine direct first-party
memchr declarations are removed (eight actual consumers and one unused
theme declaration). The existing `deadlib-text` crate remains `no_std`
and completely dependency-free, including dev/build dependencies.
The former memchr is pinned as an independent dev reference in
deadsync-simfile. The runtime dependency graph still contains memchr
through external rssp/rssp-core, serde_json and futures-util; those
third-party internals are outside this migration.

## Implementation and contract

- `find`, `find2`, `find3`, `find_any`, `rfind` and ordered
  `matches`/ `matches2` return exactly the byte offsets of the
  corresponding searches, accepting arbitrary bytes and unaligned
  slices. Duplicate needles do not duplicate matches.
- Short slices use inlined scalar, exact SWAR masks or baseline SSE2.
  Long x86 scans use cached CPUID/OSXSAVE/XGETBV capability detection
  before running AVX2. The bulk scan aligns after an initial in-bounds
  load and tests four vectors per iteration. Overlapping tails cannot
  report earlier matches because already examined bytes were known
  not to match. AArch64 NEON and portable scalar/SWAR paths cover
  other targets, including no-SSE freestanding x86-64.
- Iterators keep remaining match bits, rather than re-running a search
  for each delimiter. The first block is 16 bytes to keep restart-heavy
  callers cheap; subsequent blocks retain 32 offsets. Count consumes
  the pending bits and uses AVX2+POPCNT where supported. All scanning
  routines allocate nothing.
- The only used memmem operation is the bounded Lua long-bracket
  terminator (needle length 2?16). Native short substring search uses
  first/last/interior filtering and exact overlapping word comparisons.
  Repeated interiors with identical bookends use 64-bit masks and
  powers-of-two run expansion to reject dense near matches without
  repeated string comparisons. The bounded API intentionally is not
  a general unbounded memmem replacement.
- Lua's five special bytes are searched in a single pass rather than
  two separate searches per window. Newline counting is explicit.
  The tag parser rejects mismatching first words before comparing
  the remainder, with an exact ASCII case check for potential
  case-only differences. Song and fuzzy search use the shared
  native byte/ASCII primitives instead of duplicate substring loops.
- The four-lane tap-row fast path is extended to 5, 8 and 10 lanes.
  Fixed-size ASCII 0/1 rows with an actual terminating LF use
  packed words and ordered tap-bit iteration; other rows still
  take the original per-cell parser and native newline iterator.
  Empty/separator rows, CRLF, malformed rows, hold/roll heads and
  tails, validity and output order are unchanged.
- All explicit SIMD loads stay inside the slice. No CPU feature is
  assumed beyond the selected target baseline; AVX2 and POPCNT are
  separately checked. No generated data or third-party source
  adaptation is needed.

## Performance

Rust 1.100.0, Windows x86-64 MSVC, Intel Xeon E5-2696 v4, release
opt-level 3, fat LTO, static CRT, panic abort. Three old/old control
pairs were collected before writing the native search, and seven
alternating old/final pairs after tuning. The comparison bundle
contains actual former/final caller source snapshots (fuzzy and offset cases
were added later from the baseline source). Inputs and
results are black-boxed; batch checksums must match. Before
measurement, complete note events, Lua preprocess results, tag
values, comment-stripped bytes and rewritten offsets are compared.

Fixtures:

- 80 actual local simfiles (3,860,747 bytes), sampled at whole-file
  boundaries; real tag extraction, comment stripping and offset
  rewriting. Respectively 80, 80, and 25 whole-corpus passes.
- 100 actual UTF-8 Lua scripts (1,370,599 bytes): complete cmd syntax
  preprocessing (60 passes) and newline counts (100 passes).
- 1,681 local song titles and ten representative queries: actual
  case-insensitive substring and ASCII-only fuzzy scoring; 75 / 65 passes.
- 1,042 local asset paths: actual resolution/spritesheet hints and
  sprite-hint stripping; 500 / 350 passes.
- Real minimized note rows and measure separators extracted from the
  simfile sample: 569,895 / 248,914 / 975,336 / 364,506 bytes for
  4/5/8/10 lanes. Full note construction (15 passes) and measure
  delimiter scans (45 passes), not simply searching for LF.
- Representative font markers, network timeout strings and attack
  expressions; 200,000 / 300,000 / 300,000 repetitions.
- Short and medium raw byte searches on titles and asset paths;
  approximately 1.5 million inputs per batch, four searches each.
  Long misses on the simfile corpus (120 passes), dense iterator/count
  on 4/8-lane rows (30 passes), and bounded substring search on
  64 KiB sparse and dense almost-matching Lua bracket bodies
  (2,000 passes).

Elapsed batch medians in milliseconds (same repeat counts on both
paths); paired reduction = `100 * median(1 - native / old)`.

| Workload | Old ms | Native ms | Paired reduction | Faster pairs |
|---|---:|---:|---:|---:|
| tags | 24.07 | 18.52 | +24.22% | 7/7 |
| comments | 36.18 | 35.03 | +3.22% | 7/7 |
| lua-preprocess | 236.40 | 156.04 | +34.20% | 7/7 |
| lua-newlines | 6.97 | 5.11 | +26.75% | 7/7 |
| song-search | 33.81 | 30.55 | +9.78% | 7/7 |
| fuzzy-search | 40.71 | 38.63 | +5.19% | 7/7 |
| offset-rewrite | 11.04 | 11.00 | +0.34% | 5/7 |
| assets-dims | 74.58 | 61.05 | +18.09% | 7/7 |
| assets-strip | 88.11 | 85.31 | +3.27% | 7/7 |
| notes-4 | 28.70 | 25.58 | +10.78% | 7/7 |
| stream-4 | 7.32 | 6.22 | +15.84% | 7/7 |
| notes-5 | 18.52 | 11.28 | +39.46% | 7/7 |
| stream-5 | 12.99 | 9.59 | +25.65% | 7/7 |
| notes-8 | 37.15 | 17.21 | +53.37% | 7/7 |
| stream-8 | 9.23 | 7.40 | +19.31% | 7/7 |
| notes-10 | 20.51 | 12.33 | +39.85% | 7/7 |
| stream-10 | 13.11 | 9.83 | +24.27% | 7/7 |
| font-markup | 201.95 | 188.94 | +7.56% | 7/7 |
| timeout | 74.59 | 56.20 | +24.67% | 7/7 |
| attack-time | 50.75 | 47.69 | +5.62% | 7/7 |
| find-short | 81.49 | 38.94 | +51.95% | 7/7 |
| find-medium | 73.01 | 57.20 | +22.22% | 7/7 |
| scan-large | 53.09 | 52.87 | +0.26% | 4/7 |
| iter-dense | 52.62 | 17.35 | +67.05% | 7/7 |
| substring | 65.41 | 20.33 | +69.27% | 7/7 |

All final paired medians are positive. Raw long misses and full
offset rewrites are effectively parity (near 0.3%, within noise);
the primary parsing and search workloads improve. Baseline control
reductions range from -10.33% to +2.52%, including allocation/layout
variation in the old/old wide-note and timeout controls. The large
packed-note gains exceed that variation. The rejected experiments
included slower direct replacement in wide note parsing, an
inefficient generic substring prefilter, and a comment-pair rewrite;
the final version uses the retained faster algorithms. No claim is
made about universal SIMD throughput, filesystem I/O or frame rate.

## Validation

- 330 text/chart/simfile tests, 1,467 other consuming-crate library
  tests, and all 10 Lua cmd integration tests passed.
- Independent memchr differential tests cover arbitrary bytes, every
  relevant position/length boundary, unaligned slices, duplicates,
  first/last/all matches, counts after partial iteration, and all
  bounded substring lengths with dense near misses. All four
  differential tests also passed on 32-bit Windows (release).
- The independent scalar note-parser oracle covers mixed valid and
  malformed rows, line endings and hold/roll state for eight lane
  widths. Packed tap masks were exhaustively checked for each
  specialized width, as were the tag-prefix case comparisons.
- Native short-slice tests passed on 32-bit Windows; the focused
  short-pattern and exact-word-mask test passed under Miri.
- Locked workspace all-targets compilation passed in an isolated
  target directory after the shared build cache lost artifacts.
  Cross-target compilation passed for x86-64 Linux/FreeBSD,
  aarch64 Linux/macOS/Windows, i686 Windows, i586 Linux
  and freestanding x86_64-unknown-none (portable no-SSE path).
- 243 architecture tests passed. Two pre-existing unrelated
  notefield assertions documented in the preceding migrations
  were excluded. The dependency guard and locked normal
  dependency tree confirm no first-party runtime memchr edge.

## Reproduction

Local comparison bundle: `target/memchr-ab`. Old/final source
snapshots are in `src/old` and `src/new`, with workload runner
`src/main.rs` and `src/workload.rs`. The local simfile, Lua, note
and title/asset fixtures are not checked into source control.
Raw results: `control.csv`, `candidate1.csv` through
`candidate6.csv`. Only the final candidate6 results are retained.

```powershell
cargo run --offline --release --manifest-path target/memchr-ab/Cargo.toml -- 7
cargo test --offline --locked -p deadlib-text -p deadsync-chart -p deadsync-simfile --lib --tests
cargo test --offline --locked -p deadsync-song-lua --test unit_cmd
cargo tree --offline --locked --workspace -i memchr -e normal --depth 1
```
