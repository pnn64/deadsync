# Native GrooveStats score-submit request JSON

GrooveStats/BoogieStats now write score-submission payloads and the nested
player-options JSON string with dependency-free `deadlib-serialize`. Both
writers preserve the preceding spelling and order of keys, omitted disabled
judgment windows, integer/float spellings (including nonfinite values),
ASCII and Unicode escaping, and the compact request body. The profile-to-
options and gameplay-to-payload mapping, HTTP headers/query values, request
URLs and submission workflow are unchanged.

The request-parts builder writes directly into the final UTF-8 buffer and
returns its bytes without a separate encoding or validation pass. The
common one/two-player case stores two sorted optional slots inline rather
than allocating a tree. It still accepts every `u8` slot and any input
length; larger requests use the previous sorted map. The body retains
numeric slot ordering and last-payload-wins, while headers and query
parameters retain original order and duplicates. Common slot field names
are static, other slot keys use a stack decimal suffix, and the empty
request returns the exact empty object. The nested options writer retains
its preallocated capacity and directly returns its native string.

The initial candidate improved typical requests but lost on an unusually
large escaped payload, so it was not retained. Repeated capacity checks,
wide scans for each adjacent escape, and individual appends dominated
that input. The shared string writer now batches clustered escapes in
bounded 512-byte UTF-8-aligned chunks: it stores exact 16-byte delimiter
masks (SSE2 on x86-64, portable on other targets), reserves only the
worst-case expansion of matched bytes plus two padding bytes, copies the
plain runs, and writes packed escape bytes. It publishes the initialized
UTF-8 length once per chunk. The maximum expansion is bounded by the
number of actual escape delimiters. The masks are exact and every escape
replaces an ASCII byte; the chunk ends are scalar boundaries. Sparse
strings retain the original wide scanner, and a dense section followed
by a long plain run returns to that scanner. Unconditional batching was
rejected because it regressed sparse data. No external dependencies were
added and no service requests were made.

## Release comparison

Baseline `0b2aa9702ccfc788733b048f8b37c89419c1a7c6`, preceding actual DTOs,
request-parts function and preallocated options encoding; Serde 1.0.229,
serde_json 1.0.154 with `float_roundtrip`. Rust 1.100.0, Windows x86-64
MSVC, static CRT, fat LTO, Intel Xeon E5-2696 v4, logical CPU 8.
Each alternating old/new pair checks exact body, options, header and
query bytes before timing. The request cases time the complete local
request-parts builder including key ownership, allocations and output
consumption (with prebuilt payload/options inputs). The options cases
measure generating the actual nested options string separately. The
long case contains dense escapes, control bytes, and multibyte Unicode.
Network latency and unchanged gameplay/profile conversion are excluded.
The nine-pair old/old control paired median variation ranges from -0.9%
to +1.5% on the final fixtures.

Per-operation median nanoseconds from the confirmation trial, with paired
median elapsed-time reductions in both retained trials:

| Workload | Old / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| Options, CMod | 589.71 / 216.74 | 62.6% | 63.2% | 9/9 |
| Options, XMod | 592.69 / 213.27 | 63.5% | 63.8% | 9/9 |
| Options, MMod | 587.61 / 217.34 | 62.5% | 62.6% | 9/9 |
| Options, wide numeric fields | 593.33 / 246.36 | 58.5% | 58.6% | 9/9 |
| Options, nonfinite speed | 559.77 / 214.47 | 61.7% | 61.7% | 9/9 |
| Empty request | 269.01 / 260.41 | 4.8% | 3.2% | 8/9 |
| One player | 2510.81 / 1692.70 | 31.4% | 32.5% | 9/9 |
| One player, disabled windows | 2431.04 / 1678.25 | 30.5% | 31.2% | 9/9 |
| Two players | 3514.89 / 2104.50 | 40.4% | 40.3% | 9/9 |
| Two players, reversed order | 3530.38 / 2102.67 | 40.3% | 40.6% | 9/9 |
| Duplicate slot | 2292.94 / 1458.81 | 36.3% | 36.5% | 9/9 |
| Arbitrary slot IDs | 3534.58 / 2368.85 | 33.3% | 33.1% | 9/9 |
| Eight inputs, duplicate slots | 12078.90 / 8172.21 | 32.6% | 32.5% | 9/9 |
| Long escaped request | 26551.70 / 19595.03 | 26.6% | 26.1% | 9/9 |

All fourteen request/options cases improved beyond the control variation in
both retained trials, winning 251 of 252 paired measurements. The empty
case has the smallest gain, while typical one/two-player requests and
player-options serialization show large gains.

A separate string benchmark compares the preceding native serializer
source snapshot against the retained shared string writer. It tests both
dense and sparse escape distributions, including a dense header followed
by a long plain tail, unescaped multibyte text, and a short escaped string.
Its old/old control paired median variation is -0.3% to +0.2%.

String-only microbenchmarks (preceding native writer vs retained native
writer; positive reductions denote lower elapsed time):

| Workload | Old / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| Ordinary short string | 90.48 / 89.44 | 1.5% | 1.7% | 5/9 |
| Short escaped string | 127.45 / 123.00 | 2.5% | 0.7% | 5/9 |
| Player-options string | 514.65 / 420.95 | 19.3% | 17.5% | 9/9 |
| Repeated option strings | 6811.56 / 5393.90 | 21.1% | 19.4% | 9/9 |
| Sparse escapes near start/middle | 2284.96 / 2300.58 | -1.0% | -0.7% | 3/9 |
| Sparse escape at end | 2159.74 / 2131.90 | 0.3% | 1.9% | 6/9 |
| Dense header, sparse tail | 2650.04 / 2603.34 | 2.1% | 1.2% | 6/9 |
| Medium sparse string | 127.84 / 125.66 | 2.3% | 0.1% | 5/9 |
| Dense mixed Unicode/controls | 19448.67 / 12839.50 | 32.3% | 34.0% | 9/9 |
| Dense ASCII controls | 38372.40 / 27894.67 | 25.6% | 28.2% | 9/9 |
| Unescaped long Unicode | 2428.34 / 2457.32 | -0.3% | -1.0% | 4/9 |

Dense escaping improved by 17.5% to 34.0% in the confirmation trial.
Sparse and unescaped cases are near parity, including a small negative
paired median for the early sparse case (-0.7%) and for long unescaped
text (-1.0%, unchanged unescaped algorithm); these are not claimed as
speedups. The actual request workloads all improved.

The saved baseline sources, standalone harnesses, raw sample files, and
release executables live under `target/json-groovestats-submit-request-ab`:
`old-groovestats.rs`, `baseline-serialize`, `control-final.csv`,
`candidate-1.csv` through `candidate-4.csv` (earlier experiments),
`retained-1.csv`, `final-1.csv`, `final-2.csv`, `native.exe`,
`escape-control.csv`, `escape-candidate-6.csv`, `escape-final.csv`, and
`escape-native.exe`. The final fixtures use explicit Unicode code points.

```powershell
$root = 'target/json-groovestats-submit-request-ab'
cargo build --release --offline --manifest-path "$root/Cargo.toml" --target-dir "$root/build"
& "$root/build/release/groovestats-submit-request-ab.exe"
cargo build --release --offline --manifest-path "$root/Cargo.toml" --target-dir "$root/build" --features native
& "$root/build/release/groovestats-submit-request-ab.exe"
cargo build --release --offline --manifest-path "$root/escape-ab/Cargo.toml" --target-dir "$root/escape-build" --features control
& "$root/escape-build/release/groovestats-escape-ab.exe"
cargo build --release --offline --manifest-path "$root/escape-ab/Cargo.toml" --target-dir "$root/escape-build"
& "$root/escape-build/release/groovestats-escape-ab.exe"
```

## Validation

The isolated request suite compares the production implementation and
preceding Serde definitions, exact compact and pretty bytes, all optional
judgment count combinations, all player-option flags, nonfinite and
integer boundaries, 20,000 generated f64 and 20,000 generated f32 bit
patterns, long escaped and Unicode strings, all 256 slot IDs, and 1,000
randomized request slot lists. The native string tests exercise every
ASCII escape and delimiter lane, multibyte UTF-8 at the chunk boundaries,
dense/sparse transitions, and output reallocation and prefix preservation.

- All four new submit-request differential tests passed, along with seven
  existing GrooveStats read and response tests, eight typed tests, and
  the six value/byte-parity tests (including the retained corpus of more
  than 2,500 JSON fixtures).
- All 36 `deadlib-serialize` tests passed and Clippy with warnings denied
  passed. The serializer compiled for aarch64 macOS/Windows/Linux,
  i686 Windows, x86-64 FreeBSD/Linux, and native Windows x86-64, and
  Cargo confirms its normal dependency graph is empty.
- The locked offline workspace check and all 80 GrooveStats application
  tests passed.
