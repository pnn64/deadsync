# Native ArrowCloud read-side JSON

The current stage migrates ArrowCloud's v1 leaderboard and account reads
and bulk-score retrieve request/response. It leaves score submission,
result-image handling, device login and the GrooveStats-compatible
leaderboard route alone.

The native typed decoder keeps all public field types, required/default
semantics, field names, nested string-map last-wins behavior, positional
forms and ignored-field rules. Numeric unions no longer allocate Serde
untagged-content trees or attempt multiple deserializations. String tokens
are borrowed, trimmed and parsed directly; numeric tokens retain integer
precision and the original float fallback/saturation rules. String NaNs,
infinities and invalid numbers preserve the original per-field outcomes.
The shared decoder now defers unpositioned custom union errors until the
nearest enclosing visitor closes, matching reference object/sequence
positions on errors without changing the successful path.

The bulk request still emits the same field order, numeric leaderboard
IDs and omitted optional user ID. The previous ureq `send_json` actually
emitted pretty JSON; the native HTTP sender uses the exact same pretty
bytes, not merely an equivalent compact object.

A reusable native body reader in deadlib-net keeps ureq's 10 MiB limit and
the `NetworkError::Decode` mapping. Previously, small known-length
responses were buffered but chunked or large ones were parsed through a
byte-at-a-time reader. The native slice parser buffers the latter too,
bounded by the same limit. This trades temporary buffer storage (at most
10 MiB) for less CPU work. The error-only path locates interrupted
documents or earlier parse failures from a received prefix and retains
the reference buffered/streamed error formatting in the tested cases.
No network requests are performed in the comparison. The only added
dependency edge is the in-workspace deadlib-net -> deadlib-serialize;
deadlib-serialize itself remains dependency-free.

## Release comparison

Baseline `5824d213282f8dae002ffe2fd58477d354c71378`: actual preceding Serde schemas, Serde 1.0.229 and
serde_json 1.0.154 with float_roundtrip. Rust 1.100.0, Windows x86-64 MSVC,
static CRT, fat LTO, Intel Xeon E5-2696 v4, logical CPU 8. The cases include
the existing leaderboard fixture, three boards of generated entries,
mixed numeric/string fields, timestamps, IDs, escaped and Unicode aliases,
nested bulk-score maps up to the real 1,000-chart request limit, and
requests with the actual pretty wire format.

Timing includes decoding and allocation of the complete typed response,
result destruction, and construction of the complete request bytes.
Before timing, responses are compared including exact float bits and
canonicalized map contents, and request bytes are compared exactly. The
stream case compares the previous Serde reader over an in-memory stream
with native buffering and typed slice decode, including the buffer copy.
HTTP transport is checked separately with local constructed bodies; no
claims are made about remote latency.

Nine alternating old/old pairs establish response noise (paired medians
from -3.9% to +2.9%); a separate nine-pair pretty-wire request control is
between -0.5% and +1.4%. The final native results are paired median time
reductions, with times in microseconds per response/request.

| Workload | Serde / native median (us) | Reduction | Wins |
| --- | ---: | ---: | ---: |
| Leaderboard, existing fixture | 4.228 / 0.988 | 77.8% | 9/9 |
| Leaderboards, 3 boards x 7 rows | 43.736 / 13.296 | 68.8% | 9/9 |
| Leaderboards, 3 boards x 100 rows | 576.464 / 173.613 | 69.9% | 9/9 |
| Leaderboards, 3 boards x 500 rows | 2835.080 / 896.951 | 67.6% | 9/9 |
| Bulk score response, 1 chart | 2.323 / 1.775 | 25.3% | 9/9 |
| Bulk score response, 100 charts | 433.051 / 188.329 | 56.9% | 9/9 |
| Bulk score response, 1,000 charts | 5058.556 / 2094.966 | 56.9% | 9/9 |
| Streamed bulk response, 1,000 charts | 5393.170 / 2083.968 | 60.2% | 9/9 |
| User, no rivals | 0.290 / 0.224 | 19.3% | 9/9 |
| User, 5 rivals | 1.013 / 0.811 | 16.7% | 9/9 |
| User, 500 rivals | 51.261 / 41.654 | 21.1% | 9/9 |
| Pretty request, 0 hashes | 0.165 / 0.100 | 36.0% | 9/9 |
| Pretty request, 1 hash | 0.196 / 0.113 | 41.8% | 9/9 |
| Pretty request, 100 hashes | 3.153 / 1.847 | 40.7% | 9/9 |
| Pretty request, 1,000 hashes | 25.928 / 14.207 | 45.1% | 9/9 |

All fifteen retained workloads were faster in every one of nine pairs.
The earlier native trial was also faster on every workload by paired
median. These results apply to the measured CPU/build, not every hardware
family.

The source snapshot, complete harness, native executable and raw samples
are retained in `target/json-arrowcloud-read-ab`:
`old-arrowcloud.rs`, `control.csv` (response control; initial compact
request measurements), `request-control.csv` (actual pretty control),
`candidate-1.csv`, `final.csv`, `native.exe`.

```powershell
cargo build --release --offline --manifest-path target/json-arrowcloud-read-ab/Cargo.toml --target-dir target/json-arrowcloud-read-ab/build
& target/json-arrowcloud-read-ab/build/release/arrowcloud-read-ab.exe
& target/json-arrowcloud-read-ab/build/release/arrowcloud-read-ab.exe request-only
cargo build --release --offline --manifest-path target/json-arrowcloud-read-ab/Cargo.toml --target-dir target/json-arrowcloud-read-ab/build --features native
& target/json-arrowcloud-read-ab/build/release/arrowcloud-read-ab.exe
```

## Validation

- Five isolated ArrowCloud reference tests compare actual production schemas
  to the previous Serde implementation: exact compact/pretty request bytes,
  full-width integer boundaries, f64 bits, nonfinite strings, duplicate
  maps/fields, defaults, positional forms, unknown fields, invalid UTF-8,
  malformed prefixes, mutations and exact diagnostics.
- Eight shared typed reference tests and four previous SRPG reference
  tests pass, including top-level and nested untagged-union error positions.
- Local buffered and unknown-length response bodies are compared against
  the previous transport, including invalid UTF-8, malformed documents,
  exact and over-limit 10 MiB responses, and simulated interrupted reads
  at each prefix of representative documents.
- All 13 actual deadlib-net tests, 70 actual ArrowCloud tests and 30 native
  serializer tests passed.
- Locked offline workspace compilation, strict native serializer Clippy,
  zero-dependency graph check and metadata compilation for six Windows,
  Linux, FreeBSD and macOS targets passed.

```powershell
cargo test --locked --offline -p deadlib-net --lib
cargo test --locked --offline -p deadlib-serialize --lib --tests
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --test arrowcloud_read --test typed --test srpg_shop
cargo test --locked --offline -p deadsync-online --lib arrowcloud::tests
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
cargo tree --locked --offline -p deadlib-serialize
```
