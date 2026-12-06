# Native local score JSON persistence

Ghost score histories and Simply Love/ITGmania ITL profile files now
use `deadlib-serialize`. The score crate removes its Serde and
serde_json dependencies entirely, as well as the hashbrown Serde feature.
The remaining ArrowCloud request serializer converts leaderboard IDs
at the online boundary, preserving the same numeric request bytes.
The native codec remains dependency-free.

The schema reader supports custom field decoders for application-owned
types. ITL retains its existing hashbrown tables without conversion to
an intermediate map. The legacy EX conversion still distinguishes
percentage values from hundredths and applies the same rounding,
clamping and null/default rules. Hash-map serialization follows each
map's own iteration order; JSON object meaning and field order in
the struct schemas are unchanged.

Ghost histories preserve all f64 bits, per-history best-score rules,
missing Hard EX support, file-size and finite-value checks, error handling
and atomic replacement. The compact f64 array writer formats exact
integer/half-point scores without the general shortest-decimal
formatter, including negative zero and decimal suffixes. Arbitrary
finite floats use the existing exact formatter. It reserves enough
output capacity for a batch of whole tokens and formats directly into
that storage. Typed f64 reading collects eight-digit fractional runs
with word arithmetic and falls back to the same scalar overflow,
syntax and exact decimal conversion paths.

## Release comparison

Baseline: `7aa7ae1905a0f006b4a8934a02a30b523c1498ec`, Serde 1.0.229,
serde_json 1.0.154 with `float_roundtrip` (the application feature set).
Rust 1.100.0, Windows x86-64 MSVC, static CRT and optimized fat LTO,
Intel Xeon E5-2696 v4, logical CPU 8. The exact previous schema and
ghost persistence source were retained before edits. The five-pair
old-vs-old codec control had median changes from -2.5% to +3.2%.

The ordinary history inputs use cumulative integer and half-point
values corresponding to gameplay's ITG, EX and Hard EX weights, and
the imported-history inputs exercise longer arbitrary decimals.
The ITL datasets use the existing fixture schema, generated judgment
counts and scores, and 1,814 actual song-directory paths from the
local installation (larger datasets extend them with generated paths).
No player scores were used. Both implementations validate equivalent
parsed values and emitted output before timing; all ghost bytes and
f64 bits are compared, with ITL maps compared independent of their
random hash iteration order. Allocation and destruction are included.

The final nine-pair median elapsed-time changes:

| History points per scoring system | Decode | Encode |
| --- | ---: | ---: |
| 0 | -12.9% | -20.4% |
| 64 | -22.5% | -61.4% |
| 512 | -23.1% | -60.6% |
| 4096 | -20.2% | -56.0% |
| 65536 | -14.0% | -36.0% |
| 512, arbitrary decimals | -8.8% | -14.0% |
| 4096, arbitrary decimals | -11.6% | -15.0% |

| ITL chart entries | Decode | Encode |
| ---: | ---: | ---: |
| 0 | -11.8% | -37.3% |
| 1 | -19.0% | -36.4% |
| 64 | -22.4% | -42.2% |
| 512 | -14.1% | -37.9% |
| 4096 | -16.7% | -31.9% |

All 24 final codec workload medians improved. The initial generic ghost
writer was near parity or slower, and a batched intermediate buffer
still left arbitrary decimals near parity. The specialized score
formatting and direct output removed those regressions. Chunked
fractional digit decoding also improved the long-decimal input.

### Complete file operations

The I/O harness compiles the actual old and native ghost persistence
code and the exact ITL file read/write method bodies. It includes
old-vs-old control measurements and interleaves individual operations,
using generated profiles in the benchmark's scratch directory. The
ghost rewrite workload alternates history lengths so every operation
writes a new best-history record; the no-change workload exercises the
actual best-score check and load without writing. All resulting files
are checked for equivalent content.

| History points | Load, trials 1 / 2 | Best check, no write, trials 1 / 2 | Rewrite, trials 1 / 2 |
| ---: | ---: | ---: | ---: |
| 64 | -1.6% / +0.1% | -2.8% / -0.6% | -0.2% / +1.1% |
| 512 | -5.8% / -5.7% | -6.3% / -5.6% | +18.1% / -0.9% |
| 4096 | -14.9% / -12.6% | -14.1% / -12.9% | -5.3% / -1.0% |
| 512, imported decimals | -5.4% / -3.6% | — | — |
| 4096, imported decimals | -7.7% / -8.1% | — | — |

| ITL chart entries | Load, trials 1 / 2 | Save, trials 1 / 2 |
| ---: | ---: | ---: |
| 1 | +0.4% / +0.4% | -0.5% / -2.0% |
| 64 | -3.9% / -4.2% | -2.7% / -0.7% |
| 512 | -4.7% / -3.1% | -8.7% / -5.9% |
| 4096 | -4.5% / -4.2% | -16.4% / -12.4% |

The initial ghost rewrite trial used two profile directories and
observed a noisy 512-point result (+9.8% old-vs-old control). The
second trial interleaved both implementations on the same destination
and found -0.9%, compared with -1.0% for its old-vs-old control.
Small-profile file timings are around parity because filesystem costs
dominate them. Nontrivial ghost loads, no-op best checks, and large
ITL loads and saves improved in both trials. No small-file write
speedup is claimed.

Raw samples, source snapshots, generated inputs and the complete A/B
harness are retained locally in `target/json-score-ab`.

## Validation

The isolated reference workspace compiles the actual native wire
schemas and compares the pinned original Serde definitions, including
every prefix of representative histories and ITL files, custom EX
rounding, ignored fields, malformed data, map iteration order and
100,000 generated f64 bit patterns interleaved with exact score values.
Compact and pretty bytes and binary float bits are checked exactly.
The real ArrowCloud request test additionally checks the exact request
with and without its optional user ID.

```powershell
cargo test --locked --offline -p deadlib-serialize -p deadsync-score -p deadsync-online --lib --tests
cargo test --locked --offline --manifest-path tools/json-reference/Cargo.toml --features device-schemas,updater-schemas,score-schemas --target-dir target/json-typed-ab/reference-build --tests
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
```
