# Native ArrowCloud score submission JSON

ArrowCloud score submission now uses the dependency-free native serializer
for the complete payload: timing tuples, Miss strings, radar, judgments,
NPS and life graphs, modifiers, metadata and optional scroll. The public
payload and point types retain their names and fields through the existing
module. The native writer preserves the exact field order, spelling, numeric
values and nulls, including nonfinite floating-point fields. The actual
previous ureq sender used pretty JSON; the native sender emits those exact
pretty bytes with the same request headers and response handling. Device
login is not part of this stage.

The successful submit reply now decodes directly into the at-most-four
result-image URLs. It borrows unescaped input, trims and filters it by the
existing lowercase HTTPS and 2 KiB byte limits, and allocates only selected
URLs. The decoder still validates the entire original typed array, including
a malformed value after the fourth accepted URL. Defaults, duplicate-field
rejection and unknown-value behavior are retained.

The initial direct typed writer was faster, but large payloads improved
only modestly. The retained writer estimates the output capacity from the
timing and graph vector lengths (80, 160 and 88 bytes per respective row
plus a 2 KiB fixed allowance) before writing into it. Unusual values can
still grow the String. The shared typed f64 writer uses the existing native
float formatter directly in 24 reserved bytes of output storage, publishing
only its initialized ASCII length, rather than staging each number in a
temporary buffer. This leaves float spelling unchanged and benefits
compact typed writing as well. A reusable two-element tuple encoder and
pretty append API support the native schema.

## Release comparison

Baseline `3e57a2f56b81a40de92bd3b6900775ba1fb2582c`, exact preceding Serde schemas and result filter,
Serde 1.0.229, serde_json 1.0.154 with float_roundtrip. Rust 1.100.0,
Windows x86-64 MSVC, static CRT, fat LTO, Intel Xeon E5-2696 v4, logical
CPU 8. Generated payloads use the existing test's fields and values,
f32-promoted timing and offsets as in the production scatter conversion,
periodic Miss entries, 100 life samples on nonempty charts, and 32 to
1,000 measure-NPS points. The 20,000-note workload represents dense long
charts. Both compact and actual pretty wire bytes are compared exactly
before timing. Result responses use the existing fixture shape and
synthetic bounded replies, including a long list well under the 64 KiB
response body limit.

Timing includes construction and destruction of complete serialized
payload bytes or filtered result-image lists, not gameplay statistics
construction or remote network latency. No score submissions or requests
were made. The nine-pair old/old control ranges from -1.8% to +2.8%
paired-median variation. The direct migration and the retained optimized
writer were measured separately, with two nine-pair trials of the latter.

Median microseconds per operation (confirmation trial), paired median
reductions for both retained trials, and confirmation wins:

| Workload | Serde / native median (us) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| Pretty payload, no timing or graph points | 2.534 / 1.392 | 46.4% | 45.6% | 9/9 |
| Pretty payload, 1 Miss | 2.667 / 1.490 | 43.8% | 44.4% | 9/9 |
| Pretty payload, 100 timing notes | 37.587 / 26.597 | 30.1% | 28.6% | 9/9 |
| Pretty payload, 1,000 timing notes | 159.271 / 119.308 | 24.1% | 24.1% | 9/9 |
| Compact payload, 1,000 timing notes | 107.118 / 87.224 | 18.1% | 17.9% | 9/9 |
| Pretty payload, 5,000 timing notes | 620.044 / 488.204 | 14.3% | 18.4% | 6/9 |
| Compact payload, 5,000 timing notes | 408.770 / 366.217 | 12.2% | 11.7% | 9/9 |
| Pretty payload, 20,000 timing notes | 3170.356 / 2150.384 | 29.7% | 29.8% | 9/9 |
| Result reply, empty body | 0.007 / 0.005 | 31.7% | 32.3% | 9/9 |
| Result reply, empty image array | 0.053 / 0.042 | 21.6% | 21.1% | 9/9 |
| Result reply, 1 image | 0.378 / 0.292 | 23.2% | 18.1% | 9/9 |
| Result reply, mixed/escaped URLs | 1.478 / 0.776 | 50.4% | 49.9% | 9/9 |
| Result reply, malformed suffix | 0.755 / 0.617 | 12.9% | 16.6% | 9/9 |
| Result reply, 1,000 URLs | 103.071 / 14.572 | 84.8% | 85.3% | 9/9 |
| Result reply, oversized URL | 0.717 / 0.239 | 63.0% | 68.2% | 9/9 |

All fifteen workloads improved by paired median in both retained trials;
all fifteen won every pair of trial 1. Fourteen workloads won every pair
of the confirmation trial. The 5,000-note pretty workload had three
individual slower pairs in the confirmation despite a positive median
improvement of 18.4% (14.3% in trial 1). The results describe the measured
CPU/build rather than every supported machine.

The exact baseline source, standalone A/B harness, raw samples and native
executable are retained in `target/json-arrowcloud-submit-ab`:
`old-arrowcloud.rs`, `control.csv`, `candidate-1.csv`, `candidate-2.csv`
(first retained trial), `final.csv` (confirmation), `native.exe`.

```powershell
cargo build --release --offline --manifest-path target/json-arrowcloud-submit-ab/Cargo.toml --target-dir target/json-arrowcloud-submit-ab/build
& target/json-arrowcloud-submit-ab/build/release/arrowcloud-submit-ab.exe
cargo build --release --offline --manifest-path target/json-arrowcloud-submit-ab/Cargo.toml --target-dir target/json-arrowcloud-submit-ab/build --features native
& target/json-arrowcloud-submit-ab/build/release/arrowcloud-submit-ab.exe
```

## Validation

- Four isolated submission reference tests use the production writer and
  reply reader against the actual preceding Serde definitions: exact
  compact/pretty bytes, generated full-width f64 bits, extrema, signed
  zero, nonfinite/null values, escaping, integer bounds, nested modifiers,
  URL byte limits, positional/duplicate replies, malformed suffixes,
  prefixes and mutations.
- Eight preceding score-persistence and performance-artifact comparisons
  also passed, including dense float arrays and captured result bytes.
- All 70 ArrowCloud unit tests and 31 native serializer tests passed.
- Locked offline workspace compilation, strict native serializer Clippy,
  zero-dependency graph check and metadata compilation for six Windows,
  Linux, FreeBSD and macOS targets passed.

```powershell
cargo test --locked --offline -p deadlib-serialize --lib --tests
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --features score-schemas --test arrowcloud_submit --test score_persistence --test perf_case
cargo test --locked --offline -p deadsync-online --lib arrowcloud::tests
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
cargo tree --locked --offline -p deadlib-serialize
```
