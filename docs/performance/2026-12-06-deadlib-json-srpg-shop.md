# Native SRPG shop response decoding

The SRPG shop catalogue, owned-download list and purchase reply now use
dependency-free `deadlib-serialize`. Transport, requests, authentication,
merging, download handling, item ordering and runtime state are unchanged.

A direct replacement of Serde's owned dynamic tree produced little
improvement on the catalogue, so it was not retained. The catalogue reader
now projects only the nine columns used for display or sorting, borrowing
unescaped text and fully validating discarded values. It computes the
comma-tolerant sort numbers and plain display numbers together. It keeps
the existing stable sort and censors Jej-restricted metadata before
allocating display strings. Non-array rows are still skipped, short arrays
still create the same defaulted items, and all dynamic JSON is validated.

The previous sorted dynamic object chose the lexically first exact spelling
of a case-insensitive alias, even when the selected spelling had the wrong
value type. The native reader retains that priority, including last-wins
duplicate exact keys; it accepts the same bare arrays and object aliases.
The purchase reader projects only the error strings and eligible unlock
aliases, preserving scalar coercion and strict validation of all other
dynamic values. Download replies use a typed schema with the original
required/defaulted fields and positional forms. Row text is borrowed until
a ZIP row is selected, and relative URLs no longer need an intermediate
owned string. HTML cleanup and URL normalization produce the same text.

Differential tests also identified a pre-existing native typed-error
position discrepancy for a rejected duplicate key followed by whitespace
or a closing brace. The shared error-only path now matches the reference
object-close behavior for both duplicate and unknown field diagnostics.
No successful parsing path is changed by that correction.

## Release comparison

Baseline `8c7bbb8a1a6c6189f4296a4bdcb372f62b6d4881`, the actual preceding source with Serde 1.0.229 and
serde_json 1.0.154 with float_roundtrip. Rust 1.100.0, Windows x86-64 MSVC,
static CRT, fat LTO, Intel Xeon E5-2696 v4, logical CPU 8. The input fixture
is the original shop unit-test catalogue. Generated larger fixtures use
the same row structure, song names, HTML markup/entities, Unicode, URLs,
numeric/string costs, censored and visible songs, and rejected non-ZIP rows.
No requests were made to the real service.

The timing includes strict JSON parsing, projection, sorting, cleansing,
censorship, URL construction, output allocation and destruction; before
every pair the complete typed results are compared. The old/old control
uses nine alternating pairs, with paired median variation from -1.3% to
+2.3%. The direct native-Value candidate was near parity for the catalogue,
and the first projected candidate improved every measured workload. The
final comparison also exercises larger fully visible catalogues.

Median microseconds per complete response and paired median time reductions:

| Workload | Serde / native median (us) | Reduction | Wins |
| --- | ---: | ---: | ---: |
| Catalogue, fixture (2 rows) | 4.462 / 2.030 | 53.7% | 9/9 |
| Catalogue, fixture with censorship | 4.268 / 1.759 | 60.4% | 9/9 |
| Catalogue, alias object (32 rows) | 79.151 / 37.218 | 53.3% | 9/9 |
| Catalogue, 500 rows with censorship | 1289.666 / 529.257 | 58.2% | 9/9 |
| Catalogue, all 500 rows visible | 1368.206 / 616.160 | 55.0% | 9/9 |
| Catalogue, 1,500 rows with censorship | 3845.391 / 1384.113 | 63.1% | 9/9 |
| Catalogue, all 1,500 rows visible | 4123.178 / 2017.796 | 51.6% | 9/9 |
| Downloads, 2 rows | 1.829 / 1.342 | 25.9% | 9/9 |
| Downloads, 100 rows | 112.804 / 90.402 | 19.5% | 9/9 |
| Downloads, 1,000 rows | 1084.463 / 928.279 | 14.8% | 9/9 |
| Purchase, successful unlock | 1.256 / 0.496 | 62.0% | 9/9 |
| Purchase, error strings | 0.700 / 0.268 | 61.3% | 9/9 |
| Purchase, case aliases and mixed values | 2.193 / 0.935 | 57.2% | 9/9 |
| Purchase, no result | 0.266 / 0.050 | 82.0% | 9/9 |
| Downloads, empty result | 0.093 / 0.091 | 4.5% | 9/9 |

All fifteen retained workloads improved in all nine alternating pairs.
The measurements cover local response processing rather than network
latency, and the results describe the measured CPU rather than every
supported hardware family.

Source snapshots, the reproducible standalone harness, executable and raw
timings are retained in `target/json-srpg-shop-ab`:
`old-srpg-shop.rs`, `candidate-1.rs`, `control.csv`,
`candidate-1.csv`, `candidate-2.csv`, `final.csv`, `native.exe`.

```powershell
cargo build --release --offline --manifest-path target/json-srpg-shop-ab/Cargo.toml --target-dir target/json-srpg-shop-ab/build
& target/json-srpg-shop-ab/build/release/srpg-shop-ab.exe
cargo build --release --offline --manifest-path target/json-srpg-shop-ab/Cargo.toml --target-dir target/json-srpg-shop-ab/build --features native
& target/json-srpg-shop-ab/build/release/srpg-shop-ab.exe
```

## Validation

- Four isolated SRPG reference tests use the actual new wire module
  alongside the preceding Serde implementation: exact item ordering and
  censoring, alias priorities, duplicate fields, scalar coercion, UTF-8,
  malformed response prefixes and character mutations, required/defaulted
  fields and positional forms, numeric extremes and depth boundaries.
- Seven shared typed reference tests, including exact duplicate/unknown
  field position regressions; seven preceding Rip Packs chart/author and
  sharing reference tests also passed.
- All 14 actual SRPG shop unit tests in deadsync-online passed (catalogue,
  ownership merge, stable order, censorship, purchase handling and pack
  matching).
- All 30 native serializer tests, strict native Clippy, locked offline
  workspace compilation, zero-dependency graph check and metadata
  compilation across six Windows, Linux, FreeBSD and macOS targets passed.

```powershell
cargo test --locked --offline -p deadlib-serialize --lib --tests
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --test srpg_shop --test typed --test rip_chart_authors --test rip_share
cargo test --locked --offline -p deadsync-online --lib srpg_shop::tests
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
cargo tree --locked --offline -p deadlib-serialize
```
