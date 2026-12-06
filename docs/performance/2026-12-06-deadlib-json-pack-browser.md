# Native JSON for pack-browser responses

Migrated the read-only pack discovery response paths in `deadsync-online`:
ArrowCloud popular packs, StepManiaOnline normal and exact-credit searches,
and StepManiaOnline datatables detail pages. The request URLs, query/paging
limits, worker lifetimes, ranking, filtering, merge and publication behavior
are unchanged. Other online endpoints still use Serde. `deadlib-serialize`
remains dependency-free.

Popular and search responses use statically dispatched typed schemas with
identical default, positional and unknown-field handling. Exact-credit search
moves decoded type-name strings instead of cloning them out of the temporary
value. Datatables is intentionally different from the typed objects: its
rows are mixed dynamic JSON and rendered HTML. A naive owned native `Value`
swap was slower (about 30?32% on large detail pages), so it was rejected.

The retained detail reader projects only the four columns it uses (banner,
pack ID, game types and date), applies the original HTML extraction directly
to the projected string, and avoids building a tree of the remaining cells.
Short escaped UTF-8 strings are projected through bounded stack scratch;
long/complex escapes use the normal decoding fallback. Checked skip preserves
the dynamic Value validation contract, including invalid strings, out-of-range
numbers and nesting limits. Unknown or non-string cells are still fully
validated. Non-array rows and incomplete rows are skipped; duplicate `data`
keys retain last-wins semantics. Malformed documents take the cold dynamic
reader for matching diagnostics. The old owned-path escape kernel is retained
separately: routing it through the projection adapter produced a small long-
path cost in measurement and was not retained.

## Release comparison

Baseline `b78135bee1a8aa719160d7117b3d5779cd1e5734`, the actual preceding
Serde-derived schemas and response extraction, Serde 1.0.229 and serde_json
1.0.154 with `float_roundtrip`. Rust 1.100.0, Windows x86-64 MSVC, static CRT,
release fat LTO, Intel Xeon E5-2696 v4, logical CPU 8. Old/old control used
five alternating pairs; each candidate used nine alternating pairs. All
workloads include full parse, extraction/conversion, allocation and destruction.
Returned results are asserted equal outside the timed region. Median paired
elapsed-time changes are below (negative is faster).

Inputs use the existing checked-in captured ranking, credit and datatables
fixtures. Full-sized pages extend those shapes with unique IDs, varied
optional fields, and names from 1,681 local song directories across 41 packs.
The largest ranking is 100 entries (21,458 bytes), the search 164 results
(37,616 bytes), and datatables 200 rows (81,927 bytes). No online requests
were made during measurement. No remote network latency improvement is claimed.

| Workload | Retained improvement | Serde / native median (?s) |
| --- | ---: | ---: |
| Popular, empty | -13.7% | 0.321 / 0.290 |
| Popular, 4 entries | -16.1% | 3.045 / 2.549 |
| Popular, 100 entries | -11.6% | 61.286 / 54.161 |
| Normal search, empty | -10.5% | 0.052 / 0.046 |
| Normal search, 4 results | -13.3% | 2.258 / 1.773 |
| Normal search, 164 results | -8.6% | 208.334 / 188.847 |
| Exact credit, empty | -17.9% | 0.060 / 0.051 |
| Exact credit, 4 results | -13.2% | 3.483 / 2.963 |
| Exact credit, 164 results | -12.7% | 279.743 / 235.409 |
| Details, empty | -71.4% | 0.674 / 0.188 |
| Details, 1 row | -53.7% | 4.770 / 2.238 |
| Details, 32 rows | -37.4% | 91.515 / 56.619 |
| Details, 200 rows | -38.1% | 573.378 / 361.781 |

All thirteen retained medians improved; all populated workloads were faster
in every alternating pair of the retained trial. The preceding projection
trial also improved every workload. Mixed full page old/old controls ranged
from -8.4% to +1.2%, and the full details control was -0.9%.

A separate comparison of the previous and retained native `PathBuf` decoder
used plain, canonical Windows, long 512/1024/4096-character paths and complex
escapes. After retaining the exact old owned-path decoder implementation,
median changes were -5.4%, +1.6%, +0.4%, +1.2%, -0.5%, -1.0% respectively;
small changes are within measurement variation. The intermediate shared
projection adapter was rejected because its 512-character path was 4.1%
slower. The retained owned decoder performs the same work as before.

Raw harness, old schema snapshots, input files and samples are retained under
`target/json-online-ab`: `baseline.csv`, `candidate.csv` (owned Value trial),
`project.csv`, `final.csv` (adapter trial), `retained.csv`, `path-baseline.csv`,
`path-candidate.csv`, `path-final.csv`. The final release executable is
`retained.exe`. All generated inputs are local and are not committed.

## Behavior and verification

- 27 native codec tests, including checked projection, raw invalid bytes,
  Unicode and simple/complex escapes across the 1024-byte stack boundary.
- 22 existing pack-browser module tests (actual source files, linked with
  built application dependencies; unused download root adapter in the isolated
  harness), including filtering, scoring, row merging and banner fallback.
- 19 isolated reference tests across browser, dynamic and typed parity,
  and updater/path compatibility. The browser suite compares all captured
  prefixes and single-byte mutations, duplicate/default fields, wrong types,
  nonfinite ranges, nesting and exact error messages. The final projection
  implementation was also rerun against the application Serde artifacts.
- Strict native codec Clippy and locked offline workspace compilation;
  architecture-boundary checks. The isolated native crate has no normal,
  build or dev dependencies. Cross-compiled on six other supported targets.

```powershell
cargo test --locked --offline -p deadlib-serialize --lib --tests
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --features updater-schemas --test pack_browser --test parity --test typed --test release_cache_journal
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
```
