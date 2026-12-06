# Native lobby inbound JSON

The lobby inbound envelope and all recognized events now use the dependency-free
native codec. The envelope borrows the event name and reads an insertion-ordered
JSON value; each event then converts the already validated value into its typed
payload. The DTO fields, defaults, positional forms and routing are unchanged.
The two validation stages still report different errors: invalid envelopes
carry their original source position and no event, while invalid data carries
the event and an unpositioned schema diagnostic. Unknown events and
client-disconnected messages still validate all of their data; unknown
envelope fields retain the preceding more permissive skip behavior.

A direct typed input reader alone would change behavior: the preceding
`serde_json::Value` stage validated all nested data before interpreting it,
kept the last duplicate key at its first insertion position, and converted
scores from stored integer/f64 representations rather than from the original
decimal. The new `OrderedValue` and `ValueDecode` preserve those semantics.
Unescaped keys and strings borrow the input. Small objects use a dense ordered
vector with no hash index or additional key allocation; a hash index is created after sixteen
unique keys to bound duplicate lookup work for arbitrary larger objects.
Only strings actually used by typed payloads must become owned. The same
schema declarations generate direct and value-based decoders where needed.
The existing sorted `Value` retains its original representation and reader.

The online crate no longer declares a direct Serde dependency. Its earlier
custom outbound machine-state compatibility hook still takes a
`serde_json::Value`; that remaining compatibility boundary is not changed
by this pass. No dependency was added to deadlib-serialize.

## Release comparison

Baseline: `135dd035cbfd631fc9f4f79c2a2216a1b68a6de9`, actual preceding
Serde envelope and value-based DTO conversion, with serde 1.0.229 and
serde_json 1.0.154, `float_roundtrip,preserve_order`, indexmap 2.14.2.
Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO, Intel Xeon E5-2696 v4,
one thread pinned to logical CPU 8. The full local CPU operation begins with
a borrowed JSON message and ends with the routed typed effect or error,
including allocation/destruction. No network transport or live service
requests. The harness compares results before timing and alternates
old/new measurement order over nine pairs per workload. The old/old control
paired median range was -2.6% to +3.2%.

The first candidate shared the sorted and ordered tree container loops through
generic callbacks. Although inbound workloads were substantially faster, a
separate side-by-side prior/native sorted-reader comparison found regressions
for empty objects (-34.3%) and numeric arrays (-6.8%). Retained code keeps
the old sorted loops intact and specializes the ordered container loops.
In the retained sorted-reader control (seven workloads, nine alternating
pairs each), the paired median changes ranged from -0.9% to +1.4%, within
the measured noise. No sorted-reader speedup is claimed.

Per-operation median times in nanoseconds from the second retained trial and
paired median elapsed-time reductions in both retained trials:

| Workload | Previous / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| Search, empty | 564.91 / 272.15 | 53.8% | 51.5% | 9/9 |
| Search, 5 lobbies | 4470.06 / 2290.16 | 51.0% | 49.7% | 9/9 |
| Search, 100 lobbies | 87205.12 / 38093.00 | 54.6% | 57.9% | 9/9 |
| Empty state | 261.02 / 149.01 | 46.7% | 43.8% | 9/9 |
| State, one player with stats | 9784.61 / 3677.60 | 62.2% | 62.4% | 9/9 |
| State, two players with stats | 15590.05 / 5618.33 | 62.7% | 63.6% | 9/9 |
| State, 16 players with stats | 103898.27 / 34157.20 | 67.3% | 66.9% | 9/9 |
| Lobby left | 542.79 / 254.20 | 54.4% | 53.3% | 9/9 |
| Response status | 1062.79 / 483.19 | 55.8% | 54.1% | 9/9 |
| Client disconnected | 163.16 / 74.25 | 57.7% | 55.0% | 9/9 |
| Unknown event with full state | 14385.86 / 3983.62 | 71.5% | 72.7% | 9/9 |
| Unknown event, null data | 195.32 / 110.75 | 45.4% | 43.2% | 9/9 |
| Malformed envelope, early | 828.43 / 682.77 | 16.8% | 16.7% | 9/9 |
| Malformed envelope, late | 14807.42 / 5276.52 | 62.8% | 63.2% | 9/9 |
| Invalid typed data | 1276.18 / 700.24 | 48.1% | 46.3% | 9/9 |
| Repeated fields | 1967.68 / 925.95 | 50.1% | 52.5% | 9/9 |
| Data before event name | 6591.36 / 2475.54 | 62.4% | 62.4% | 9/9 |
| Positional envelope and DTO | 470.08 / 354.30 | 15.5% | 26.0% | 9/9 |
| Long escaped player names | 22711.22 / 14322.60 | 38.4% | 38.0% | 9/9 |

All nineteen workloads improved beyond the old/old variation in both
retained trials (341 of 342 individual pairs won). These are local decoding
times on the stated CPU, not network latency.

The saved baseline sources, benchmark binaries, harness and raw samples are
under `target/json-lobby-inbound-ab`: `control.csv`, `candidate-1.csv`,
`confirmation.csv` (shared-loop candidates), `legacy-comparison.csv`
(rejected shared-loop control), `legacy-specialized.csv`, `specialized-1.csv`
and `specialized-2.csv` (retained). The legacy control builds the archived
preceding native codec as a separate dependency.

```powershell
cargo build --release --offline --manifest-path target/json-lobby-inbound-ab/Cargo.toml --target-dir target/json-lobby-inbound-ab/build --bin lobby-inbound-ab
& target/json-lobby-inbound-ab/build/release/lobby-inbound-ab.exe
cargo build --release --offline --manifest-path target/json-lobby-inbound-ab/Cargo.toml --target-dir target/json-lobby-inbound-ab/build --features native --bins
& target/json-lobby-inbound-ab/build/release/lobby-inbound-ab.exe
& target/json-lobby-inbound-ab/build/release/legacy.exe
```

## Validation

The isolated reference test imports the actual native parser and the preceding
Serde DTOs and compares the complete routed effect or diagnostic. It covers
every event, defaults, positional forms, syntax/data error precedence, all
fixture prefixes and character mutations, duplicate and escaped-equivalent
keys, large objects, strict versus ignored values, recursion limits,
nonfinite f32 conversion from finite f64, signed zero and 10,000 generated f64
patterns with exact f32 bit comparisons. The core tests also verify borrowed
strings, first insertion order and the wide-object hash-index transition.
The existing sorted-value/typed corpus and prior lobby outbound/machine suites
remain separate reference tests.

- All 40 native codec tests and strict Clippy passed.
- 12 ordered lobby reference tests and 14 default sorted-value/typed
  reference tests passed.
- All 53 lobby application tests and locked offline workspace checking
  passed.
- Five targeted architecture-boundary tests passed, including the new
  inbound no-Serde guard.
- Dependency-free codec metadata compiled for Windows x86/ARM64, Linux
  x86-64/ARM64, macOS ARM64 and FreeBSD x86-64 in addition to the native
  Windows x86-64 build.