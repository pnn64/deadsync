# Native Rip Packs chart and author catalogue readers

Migrated the Rip Packs chart facts and author catalogue JSON in
`deadsync-online`. The existing requests, cache and publication policy,
author ranking/deduplication, meter coercion, optional length and measure
rules, and keyboard classification are unchanged. Other Rip Packs schemas
(list files and share requests) remain on their previous readers.

The preceding chart parser deserialized the entire response three times:
first the required chart metadata, then optional length/measure counts, and
then optional note shapes. The latter allocated nested vectors and a string
for every note cell, only to count taps, hold/roll heads, jumps and hands.
The native reader folds the counts directly while consuming the rows, never
materializing those note containers or the normal one-character cell strings.
A chart response in object form uses a single traversal for all three views.
The existing saturating counts and exact floating-point keyboard thresholds
are preserved.

The three original views intentionally have distinct failure rules. A bad
song length must not reject chart metadata or keyboard detection; a malformed
note shape still counts as a measure if the array itself can be read; a bad
`npsavg` affects keyboard detection only. Duplicate keys also invalidate only
the views that used them. The first combined prototype retried the entire
document with three independent readers. It regressed a tiny odd-shaped reply
by 42%, so it is not retained. The final `Reader::attempt` checkpoints the
input slice and container depth, and rewinds only the failed field. The more
permissive count-only view or original ignored-value validation then consumes
it. The required chart fields retain their original diagnostics and duplicates
remain errors. Positional struct forms still use independent native decoders
because the original three field orders differ.

The author reader uses the same typed schema and Unicode lowercase deduplication,
and moves already-trimmed names directly into the output instead of copying them.
The native JSON crate is dependency-free.

## Release comparison

Baseline `188cc0cdc7a86e6128aa23669ccc50f18dd06e4d` (the preceding Serde
chart/author sources; the concurrently committed Lua change does not affect
these readers). Serde 1.0.229 and serde_json 1.0.154 with `float_roundtrip`.
Rust 1.100.0, Windows x86-64 MSVC, static CRT, release fat LTO, Intel Xeon
E5-2696 v4, logical CPU 8. Old/old control: five alternating pairs, retained
old/native: nine. All timings include full extraction, returned values,
allocation and destruction. Exact returned results are asserted before timing.
Reported changes are paired median elapsed-time reductions.

The small chart and five-author inputs are the already checked-in captured
service fixtures. The other valid chart inputs use the original response
shape with complete four-column note rows taken from local simfiles (251
candidate charts obtained during the scan). Regular contains 2,000 rows in
128 measures (37,528 bytes); dense contains 5,968 rows in 1,295 measures
(118,583 bytes); marathon contains 20,132 rows in 1,521 measures (375,570
bytes). The metadata/fixed tempo sample is held constant apart from duration
and chart size. The odd late case changes the last note cell of the regular
chart to a number, the odd small case is the service's previously tested
wrong-shaped measure, and the positional case exercises the old struct-array
form. Author lists extend the captured shape with local credit names and
synthetic variants, including both duplicate-heavy and unique 1,000-entry
cases. No live service requests were made.

| Workload | Reduction | Serde / native median (?s) |
| --- | ---: | ---: |
| Small chart fixture | 72.5% | 6.306 / 1.717 |
| Regular chart | 91.3% | 1551.395 / 133.880 |
| Dense chart | 90.0% | 4463.088 / 443.676 |
| Marathon chart | 90.1% | 13818.800 / 1354.312 |
| Odd small chart | 35.6% | 1.382 / 0.887 |
| Odd late chart | 74.7% | 1180.495 / 308.035 |
| Positional chart | 17.8% | 1.964 / 1.615 |
| 5 authors | 25.9% | 3.827 / 2.850 |
| 100 authors | 26.2% | 57.636 / 42.363 |
| 1,000 authors, duplicate-heavy | 24.1% | 564.230 / 420.419 |
| 1,000 authors, unique | 32.8% | 628.953 / 414.956 |

Every one of the eleven retained workloads was faster in **all nine pairs**.
The old/old control was -2.7% to +2.7%. Measured elapsed time covers the
complete response-to-facts and response-to-author-list operations, not remote
HTTP latency. No end-to-end network speedup is claimed.

Raw harness, old sources, local inputs and measurements remain in
`target/json-rip-ab`: `baseline.csv`, `candidate.csv`, `full-baseline.csv`,
`full-candidate.csv` (rejected whole-document retry), `speculative.csv`
(retained). The final release executable is `speculative.exe`.

## Validation

- 28 native codec tests including repeated failed nested speculative views,
  cursor/depth restoration and strict fallback syntax validation.
- The 14 existing chart and author module tests passed using actual source
  modules and built application dependencies in the focused harness. Its
  unexercised cache/publishing adapters are not involved in the parser tests.
- Three isolated Serde reference tests compare every captured prefix, single-
  byte mutations, duplicate fields, type coercion, deep ignored values,
  positional forms, independently failed optional views, 400 generated note
  shapes with threshold cases, Unicode and case-insensitive author deduplication.
- Full locked offline workspace compilation, strict serializer Clippy,
  architecture-boundary checks, zero native dependencies and six supported
  cross-compilation targets.

```powershell
cargo test --locked --offline -p deadlib-serialize --lib --tests
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --test rip_chart_authors
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
```
