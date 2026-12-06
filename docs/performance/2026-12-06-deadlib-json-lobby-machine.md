# Native typed lobby machine state

The normal lobby machine provider now returns the existing typed player
records directly as `LobbyMachineState`. The player fields, optional
judgments, score and ex-score values, local player selection, profile name
normalization and readiness rules are unchanged. The native encoder
preserves the complete preceding ordered object bytes, including null
slots and stats, field order, exact f32-to-f64 widening, nonfinite-to-null
conversion and signed zero. The former dynamic machine constructor,
including all object/key allocations and `serde_json::to_value` calls,
has been removed from the application.

The existing outbound writer and signature cache are generic over the
machine wire representation. The default socket worker selects the typed
provider once before entering its loop, so normal create/join/update
requests no longer construct or traverse an intermediate JSON tree.
Default signature fallback and the stored semantic-cache input likewise
use typed machine state. The profile snapshot, worker ownership and
command/connection handling remain unchanged.

The public custom hook constructor still accepts the existing arbitrary
insertion-ordered `serde_json::Value` callback. This compatibility route
retains borrowed insertion-ordered Value compatibility and exact bytes; typed
and custom signatures can compare against one another. The default
provider and custom callback remain selected separately, and callback
invocation stays outside the signature-cache lock. This stage removes
Serde tree construction by the application, not the custom compatibility
boundary or inbound Serde decoding. The judgment type retains its
inbound Deserialize implementation only. No new production dependency
was added, and the serializer remains dependency-free.

The first native candidate was much faster for typed states, but one
confirmation run showed a small regression on the legacy custom update.
The second adapter computed exactly the same capacity hint by inspecting
its first two object values directly, instead of building a filter/take
iterator chain, and inlined its transitional forwarding methods. It
improved updates but signature timings still varied. The retained custom
machine adapter additionally appends compact JSON directly, eliminating
the general pretty-capable visitor state, while using the shared native
number and string writers. The generic outbound envelope retains the
pretty-capable adapter. The custom representation, object order and bytes
remain unchanged. A separate compatibility benchmark covers six data
shapes and update, signature and reusable cache operations for each.

## Release comparison

Baseline `fe674ff52262b549d22ce05a7ab44feb652c0a48`, the actual preceding
ordered Value machine constructor and preceding native outbound writer.
That is a stronger baseline than the original Serde outbound serializer:
this pass measures the incremental improvement after the last migration.
Serde 1.0.229, serde_json 1.0.154 with `float_roundtrip` and
`preserve_order` (indexmap 2.14.2); Rust 1.100.0, Windows x86-64 MSVC,
static CRT, fat LTO, Intel Xeon E5-2696 v4, pinned to logical CPU 8.
The harness compares exact old/new output or cache results before each
pair. Full construction cases start with borrowed local names/stats,
select the active/joined slots, construct the state, serialize the entire
message or signature and consume the result. Prebuilt cases isolate
encoding. The two unchanged custom-hook cases are regression controls,
not an optimization target. No actual socket transport/service calls
were made. Nine-pair old/old control paired median variation ranged
from -4.3% to +3.6%, with custom-update -0.3% and custom-signature -1.9%.

Per-operation median nanoseconds from the confirmation trial, with paired
median elapsed-time reductions in both retained trials:

| Workload | Previous / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| Construct/update fallback P1 | 2003.63 / 456.58 | 76.9% | 78.3% | 9/9 |
| Prebuilt update fallback P1 | 305.84 / 232.32 | 24.4% | 25.8% | 9/9 |
| Construct/update fallback P2 with stats | 4759.80 / 641.78 | 88.3% | 86.6% | 9/9 |
| Prebuilt update fallback P2 | 745.19 / 384.42 | 47.3% | 48.5% | 9/9 |
| Construct/update one player | 4375.80 / 660.29 | 80.4% | 84.8% | 9/9 |
| Prebuilt update one player | 770.36 / 392.75 | 48.6% | 48.3% | 9/9 |
| Construct/join one player | 4387.45 / 703.95 | 84.6% | 84.4% | 9/9 |
| Construct/signature one player | 4372.10 / 664.94 | 79.2% | 84.7% | 9/9 |
| Construct/cache one player | 4269.52 / 641.66 | 86.1% | 85.9% | 9/9 |
| Construct/update two players no stats | 4098.96 / 849.39 | 81.5% | 79.3% | 9/9 |
| Prebuilt update two players no stats | 484.79 / 364.34 | 26.7% | 25.7% | 9/9 |
| Construct/update two players with stats | 8453.16 / 1640.51 | 81.4% | 80.5% | 9/9 |
| Prebuilt update two players with stats | 1437.53 / 715.60 | 45.8% | 49.0% | 9/9 |
| Construct/join two players | 8562.59 / 1791.62 | 80.3% | 79.6% | 9/9 |
| Construct/signature two players | 8643.36 / 1721.34 | 81.3% | 80.7% | 9/9 |
| Construct/cache two players | 8814.44 / 1715.66 | 81.2% | 80.7% | 9/9 |
| Construct/update long escaped | 11412.14 / 4097.22 | 64.3% | 64.3% | 9/9 |
| Prebuilt update long escaped | 3809.56 / 3031.33 | 20.7% | 18.8% | 9/9 |
| Construct/update empty machine | 513.21 / 90.70 | 83.3% | 81.8% | 9/9 |
| Prebuilt update empty machine | 129.06 / 84.29 | 27.8% | 33.1% | 9/9 |
| Legacy custom update | 228.46 / 210.62 | 7.0% | 6.7% | 9/9 |
| Legacy custom signature | 227.35 / 214.34 | 2.0% | 6.7% | 8/9 |

All twenty typed workloads improved beyond the control variation in both
retained trials, winning all 360 typed pairs. Both representative legacy
custom operations also improved in both retained trials; the full main
benchmark won 390 of 396 pairs. These timings measure local CPU work.

The separate compatibility benchmark compares the same preceding native
Value writer with the retained compact adapter for six payload shapes
and three operations each. Its old/old control variation was -3.4% to
+4.5%. Paired reductions below zero are reported rather than hidden:

| Workload | Previous / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| update-empty | 75.20 / 69.41 | 2.8% | 0.1% | 6/9 |
| signature-empty | 74.81 / 76.78 | -0.3% | -0.9% | 3/9 |
| cache-empty | 14.33 / 12.01 | 17.6% | 16.2% | 8/9 |
| update-scalar | 73.68 / 73.93 | -1.0% | 0.9% | 7/9 |
| signature-scalar | 72.55 / 73.79 | 4.8% | -1.3% | 3/9 |
| cache-scalar | 14.00 / 11.12 | 16.6% | 16.9% | 9/9 |
| update-small | 220.48 / 199.87 | 10.0% | 5.4% | 7/9 |
| signature-small | 221.30 / 205.38 | 6.1% | 6.5% | 9/9 |
| cache-small | 153.41 / 135.72 | 8.2% | 10.2% | 9/9 |
| update-two-players | 1302.74 / 1209.43 | 4.6% | 5.9% | 8/9 |
| signature-two-players | 1306.93 / 1246.62 | 4.0% | 5.0% | 9/9 |
| cache-two-players | 1281.81 / 1226.33 | 5.8% | 5.3% | 8/9 |
| update-wide-array | 15429.72 / 13863.17 | 10.7% | 10.7% | 9/9 |
| signature-wide-array | 15109.39 / 14162.33 | 8.6% | 13.5% | 6/9 |
| cache-wide-array | 14899.28 / 13405.17 | 10.4% | 9.8% | 8/9 |
| update-long-escaped | 6257.67 / 6310.91 | 0.2% | -1.5% | 2/9 |
| signature-long-escaped | 6381.64 / 6043.89 | -0.1% | 1.9% | 5/9 |
| cache-long-escaped | 5715.31 / 5717.31 | 0.8% | 1.6% | 5/9 |

The small, realistic two-player and wider array custom payloads improved.
Empty/scalar and large escaped operations remain approximately at parity
where their reductions fall within the control variation; the largest
negative paired median in the confirmation is -1.5%. These unchanged
compatibility cases are not claimed as universal speedups.

Saved baseline source, harness and raw measurements are at
`target/json-lobby-machine-ab`: `old-lobbies.rs`, `old-outbound-wire.rs`,
`control.csv`, `candidate-1.csv`, `final.csv` (rejected experiment),
`candidate-2.csv`, `confirmation-2.csv`, `confirmation-3.csv` (intermediate
experiments), `candidate-3.csv`, `final-retained.csv`, `native.exe`,
`custom-control.csv`, `custom-candidate-3.csv`, `custom-final.csv`,
`custom-native.exe`.

```powershell
cargo build --release --offline --manifest-path target/json-lobby-machine-ab/Cargo.toml --target-dir target/json-lobby-machine-ab/build --bin lobby-machine-ab
& target/json-lobby-machine-ab/build/release/lobby-machine-ab.exe
cargo build --release --offline --manifest-path target/json-lobby-machine-ab/Cargo.toml --target-dir target/json-lobby-machine-ab/build --features native --bin lobby-machine-ab
& target/json-lobby-machine-ab/build/release/lobby-machine-ab.exe
cargo build --release --offline --manifest-path target/json-lobby-machine-ab/Cargo.toml --target-dir target/json-lobby-machine-ab/build --bin custom
& target/json-lobby-machine-ab/build/release/custom.exe
cargo build --release --offline --manifest-path target/json-lobby-machine-ab/Cargo.toml --target-dir target/json-lobby-machine-ab/build --features native --bin custom
& target/json-lobby-machine-ab/build/release/custom.exe
```

## Validation

The isolated native machine reference suite uses actual preceding
constructors and the production typed encoder, checking all join/active
side/ready combinations, name prefix and whitespace normalization,
optional and nonfinite scores, exact compact/pretty/envelope bytes, long
Unicode/control escapes, 10,000 generated f32 patterns and judgment
counts, empty slots and cross-representation signature cache behavior.
The existing ordered outbound reference suite also uses the actual new
machine trait and verifies arbitrary legacy custom payload bytes.

- Four machine-state and five outbound differential tests passed on the
  retained code.
- Locked offline workspace compilation and all 53 lobby application tests
  passed, including typed and custom command dispatch and semantic-cache
  parity.
- Four targeted architecture-boundary tests passed. The profile snapshot
  guard still verifies one snapshot read after the pure machine helpers
  moved into their own module.
