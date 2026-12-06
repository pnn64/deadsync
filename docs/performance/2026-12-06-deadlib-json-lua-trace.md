# Native Lua live-call trace JSON

The production live-trace observer no longer constructs Serde Value trees.
It retains the native ordered value type in remembered object labels,
pending attempts, arguments/results and the structured sink. Fixed trace
schemas are built with known, distinct literal keys; static labels borrow
their strings, owned source/name/operation strings and nested values move
directly into the event, and attempted events reserve enough space for
their usual completion fields. Insertion-position replacement is retained
when error details override the original kind or results update an
already-present field.

The Lua stack traversal, actor ancestry and identity lookup, source and
callback filtering, error handling, reservation timing, nested-call flush
order, and Lua return behavior remain unchanged. Method operation strings
are created only on an observed branch and moved into the event. The
production trace logger generates exact compact JSON with the native codec.
The feature-gated trace sink takes native values without a text round trip.
Existing Serde reference tests convert only at their test boundary, moving
owned strings instead of serializing and reparsing the tree. Serde JSON
is now optional under test-support and dev-only otherwise; the normal
deadsync-song-lua direct dependency graph contains no serde_json. The
floating-point roundtrip feature remains active in the Serde test graph.
The pinned transitive rssp crate uses Serde Number for report output,
not production JSON input, so its normal feature unification does not
change an application JSON reader.

## Performance

Baseline `8dacf39697e717eaf1997f5a6430775220a3c938`, actual preceding ordered Serde trace
construction expressions and map extension, extracted into corresponding
builder functions with the original source snapshot retained. The
candidate imports the actual production builder module. Serde 1.0.229,
serde_json 1.0.154 with `float_roundtrip,preserve_order` and indexmap 2.14.2.
Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO, Intel Xeon E5-2696 v4,
logical CPU 8. Fourteen synthetic trace shapes, including full attempted
method events with completed results, caught errors, special actor calls,
replaced error kinds and nested value arrays. Three measured boundaries:
construct/drop, construct/format/drop, and format prebuilt value. Complete
formatted JSON bytes are compared before timing, including order and
escaped strings. Lua binding invocation and actual logger I/O are
unchanged and are outside these local JSON measurements. Nine alternating
pairs per workload, two retained trials. Old/old paired median variation:
-4.1% to +4.0%.

Second trial build-plus-format median nanoseconds, and paired median
elapsed-time reductions for both retained trials:

| Shape | Build+format previous / native (ns) | Build reduction trials 1/2 | Build+format reduction trials 1/2 | Prebuilt formatting reduction trials 1/2 |
| --- | ---: | ---: | ---: | ---: |
| number | 136.21 / 103.78 | 27.4% / 8.5% | 23.0% / 24.4% | 17.8% / 20.6% |
| nonfinite | 950.27 / 220.32 | 80.0% / 79.1% | 77.8% / 76.9% | 76.3% / 76.7% |
| nil | 560.40 / 158.65 | 73.1% / 73.0% | 68.7% / 70.9% | 62.2% / 64.0% |
| function | 1644.31 / 337.29 | 81.2% / 80.9% | 78.8% / 78.5% | 77.7% / 77.4% |
| actor | 1463.02 / 578.80 | 54.5% / 53.6% | 61.0% / 61.6% | 75.7% / 75.0% |
| label | 1186.57 / 337.92 | 63.8% / 63.9% | 72.8% / 72.2% | 80.4% / 80.2% |
| command | 2992.07 / 674.56 | 85.0% / 85.0% | 76.5% / 76.3% | 63.0% / 61.0% |
| query | 3832.40 / 1025.08 | 80.4% / 80.6% | 73.8% / 73.9% | 63.2% / 63.8% |
| actor-call | 6651.77 / 1873.85 | 77.4% / 77.6% | 71.7% / 73.0% | 56.3% / 57.2% |
| large-nested | 46997.64 / 16404.14 | 67.1% / 66.9% | 64.1% / 64.5% | 52.0% / 51.7% |
| result-error | 4141.20 / 1135.85 | 78.7% / 79.2% | 73.8% / 74.0% | 62.1% / 63.3% |
| special | 3666.18 / 1015.40 | 80.6% / 80.6% | 73.5% / 73.4% | 61.9% / 62.0% |
| attempt-error | 7562.80 / 1602.02 | 86.4% / 86.6% | 78.8% / 79.5% | 60.1% / 60.5% |
| escaped | 16138.30 / 5791.30 | 76.4% / 76.1% | 63.1% / 62.6% | 56.7% / 57.8% |

All 42 workloads improved beyond the control variation in both trials.
The native implementation won 755 of 756 individual pairs. The
benchmark measures local JSON work, not a whole game frame.

Saved sources, release harness, executable and samples:
`target/json-lua-trace-ab`, including `old-live-trace.rs`,
`old-trace-capture.rs`, `src/old.rs`, `control.csv`,
`candidate-1.csv` and `retained.csv`.

```powershell
cargo build --release --offline --manifest-path target/json-lua-trace-ab/Cargo.toml --target-dir target/json-lua-trace-ab/build
& target/json-lua-trace-ab/build/release/lua-trace-ab.exe
cargo build --release --offline --manifest-path target/json-lua-trace-ab/Cargo.toml --target-dir target/json-lua-trace-ab/build --features native
& target/json-lua-trace-ab/build/release/lua-trace-ab.exe
```

## Validation

The isolated reference suite imports the actual native event builders and
compares exact compact bytes against the preceding Serde expressions:
number and nil markers, fixed actor/function and steps metadata, commands,
method attempts and completions, error-kind replacement at the original
position, path updates, escaped values, nested arrays, and 10,000
generated f64 patterns. Production observer and sink state transitions
are exercised separately by the native live-scene and queue fixtures.

- Three isolated trace reference tests and both existing Lua broadcast
  reference tests passed.
- The production nested-attempt queue test passed, including native sink
  delivery in entry order and in-place error-kind replacement.
- Four targeted live-scene observer tests passed, including authored
  commands, setter arguments/results/tween time, queries, actor ancestry
  and numeric player-option paths.
- The complete unit_live suite (test executable compiled with opt-level 0;
  runtime dependencies retain their configured optimization) passed 142
  of 153 tests. Its 11 failures are exactly the previously confirmed
  baseline draw-frame, transform, clock and gameplay-stat failures from
  the prior migration. The new trace test passed. Log:
  target/json-lua-trace-ab/unit-live-suite.log.
- Locked offline normal and test-support crate checks, workspace checking,
  and application semantic-parity test compilation passed.
- Three targeted architecture-boundary tests passed. The normal direct
  dependency listing contains no Serde JSON.