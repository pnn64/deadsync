# Native GrooveStats score-submit response JSON

The GrooveStats and BoogieStats submit response now uses dependency-free
`deadlib-serialize` directly. The actual public wire types are shared with
existing player/result/progress conversion code as before, including the
leaderboard entries migrated in the preceding pass (their transitional
Serde derive is now removed). The request body, HTTP transport, response
text/body-snippet behavior, API error trimming and conversion into scores,
retry status, quest downloads and event UI remain unchanged.

The old numeric unions accepted integers, floats, strings and null with
three distinct coercion rules. The native decoder borrows strings where
possible, preserves exact unsigned truncation and signed saturation/
rounding, and retains the f32 two-decimal tier-string formatting. Other
values still receive the preceding untagged-union diagnostic after JSON
validation. Required positional fields remain required, even when they
are optional in an object. No service requests were made.

The first native schema improved the larger event and board workloads
but the small accepted response was not faster. The root has two large
inline optional player records, each of which can contain two inline
optional event records. Staging these records in separate `Option`s and
moving them through nested result values did unnecessary work when only
a few fields were present. A second candidate introduced an opt-in native
object schema that initializes one result, assigns present fields there,
and tracks duplicate fields with a bitset. A third moved the result out
of the object-visitor return. Both were insufficient on small responses.
The retained implementation additionally decodes populated nested schema
options directly into their destination slots, eliminating large
intermediate `Option` return values. Empty objects use the existing
compact shortcut. Ordinary schemas retain their previous visitor and
positional behavior; the in-place option is limited to defaultable
structs. The decoder retains duplicate/unknown handling, unsigned/signed
coercions, nested depth limits and exact errors. No unsafe code or
external dependencies were added.

## Release comparison

Baseline `9bda9ddcf66df8cae3b259424a6937c519f1db64`, actual preceding DTOs
and Serde 1.0.229 / serde_json 1.0.154 with `float_roundtrip`. Rust 1.100.0,
Windows x86-64 MSVC, static CRT, fat LTO, Intel Xeon E5-2696 v4 pinned to
logical CPU 8. The existing application submit test response supplies
both formatted and compact fixtures, with generated boards of 7, 100
and 500 rows per board across GS, EX and ITL. Before timing, the full
schema output and errors are compared. Timings include parsed result
allocation and destruction and use the `str` boundary from the actual
HTTP handler. They exclude remote network latency and the unchanged
HTTP body reader. Nine-pair old/old paired-median control variation
was -1.5% to +3.0% depending on workload.

Per-operation elapsed-time medians in nanoseconds from the confirmation
trial, with paired median reductions in both retained trials:

| Workload | Serde / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| Empty object | 112.44 / 78.03 | 34.1% | 28.8% | 9/9 |
| API error string | 236.94 / 202.24 | 12.7% | 12.8% | 8/9 |
| Default player object | 229.31 / 150.30 | 33.3% | 35.0% | 9/9 |
| Small accepted response | 460.30 / 336.93 | 23.8% | 25.1% | 9/9 |
| Event numeric fields | 2884.94 / 1405.76 | 48.7% | 49.6% | 9/9 |
| Invalid event union | 2154.84 / 335.77 | 84.7% | 84.8% | 9/9 |
| Full formatted fixture | 18538.61 / 7581.64 | 60.9% | 59.0% | 9/9 |
| Full compact fixture | 15890.32 / 5390.95 | 69.4% | 66.9% | 9/9 |
| Leaderboard, 21 rows | 26249.08 / 14047.32 | 48.2% | 45.8% | 9/9 |
| Leaderboard, 300 rows | 175624.29 / 140977.14 | 22.0% | 20.7% | 9/9 |
| Leaderboard, 1,500 rows | 909261.67 / 712463.33 | 12.6% | 14.8% | 9/9 |

All eleven workloads improved beyond the control variation in both
retained trials. The native implementation won 197 of 198 paired
measurements; confirmation-trial elapsed reductions range from 12.8%
to 84.8%. These are local decode timings on the measured machine,
not remote request latencies.

The baseline, independent harness, raw samples and release executable
are under `target/json-groovestats-submit-ab`: `old-groovestats.rs`,
`old-read-wire.rs`, `fixture.json`, `control.csv`, `candidate-1.csv`,
`candidate-2.csv`, `candidate-3.csv`, `candidate-4.csv`, `final.csv`,
`native.exe`.

```powershell
cargo build --release --offline --manifest-path target/json-groovestats-submit-ab/Cargo.toml --target-dir target/json-groovestats-submit-ab/build
& target/json-groovestats-submit-ab/build/release/groovestats-submit-ab.exe
cargo build --release --offline --manifest-path target/json-groovestats-submit-ab/Cargo.toml --target-dir target/json-groovestats-submit-ab/build --features native
& target/json-groovestats-submit-ab/build/release/groovestats-submit-ab.exe
```

## Validation

- Three isolated submit response reference tests compare actual native
  and preceding Serde DTOs across the existing response fixture (pretty
  and compact), all tested prefixes, byte mutations (including invalid
  UTF-8), positional/default/missing fields, duplicate fields, exact
  errors and depth, and numeric unions across boundaries and 10,000
  generated float bit patterns. The coercion test covers all thirteen
  event numeric fields and the tier and stat-improvement fields.
- Four GrooveStats read and eight typed reference tests also passed.
- All 34 serializer tests passed, including the new nested in-place
  schema tests for aliases, duplicates, optional/positional/defaulted
  fields and custom field decoding. Serializer Clippy with warnings
  denied passed.
- Serializer metadata compiled for aarch64 macOS/Windows/Linux, i686
  Windows, x86-64 FreeBSD/Linux and native x86-64 Windows. The crate
  remains dependency-free in Cargo's normal dependency graph.
- Locked offline workspace check and all 80 GrooveStats application
  tests passed, including event progress, unlocks, score import, error
  mapping, retry handling and existing request compatibility.
