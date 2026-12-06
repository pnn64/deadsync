# Native lobby outbound message and signature JSON

The lobby outbound message generation and machine-state signatures now
write using dependency-free `deadlib-serialize`. Search and leave are
fixed compact messages, and create/join/update/select-song write their
fixed wire envelopes directly. Song info uses a native typed schema with
the preceding field order, null optionals and exact f32-to-f64 widening.
The event names, command routing, password/code handling, transport and
machine-state cache transitions are unchanged.

The existing machine-state provider (including custom runtime hooks)
still returns the application's insertion-ordered `serde_json::Value`.
This is a deliberate transitional boundary: a borrowed adapter walks
that existing tree and emits it through the native writer, preserving
all scalar types and recursively preserving key insertion order. It
does not clone, sort or convert it into another tree. This preserves
arbitrary custom hook shapes and exact byte-based signature semantics;
replacing it prematurely with a sorted map would not preserve those
semantics. The production Cargo feature graph enables `preserve_order`
through rssp, but not Serde's arbitrary-precision-number feature. The
reference feature uses the same graph (indexmap 2.14.2). Only the
serialization pass is replaced here; machine-state Value construction
and lobby inbound deserialization are the remaining migration boundaries.

Fixed envelope parts no longer go through serde serializers, and the
new writer reserves a bounded buffer estimate for one/two-player states,
while retaining arbitrary payload support. Positive integer Values use
the native unsigned writer directly, negative integers use the signed
writer, and floating values retain the complete f64 representation.
The existing signature cache still reuses and swaps its two String
buffers, now writing directly through the native value adapter instead
of formatting the Serde Value's Display implementation. No dependencies
were added to any production crate. No service requests were made.

## Release comparison

Baseline `c137a11e29fd237930e8cc6a238d808816edad5a`, preceding actual
outbound helpers, machine-state constructor, signature and cache methods,
Serde 1.0.229, serde_json 1.0.154 with `float_roundtrip` and
`preserve_order`. Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO,
Intel Xeon E5-2696 v4, pinned to logical CPU 8. Before each pair the
harness checks complete exact output or cache equality behavior.
The workloads cover static/empty, arbitrary insertion-ordered, normal
one/two-player and long escaped payloads, song selection, standalone
signatures and reusable caches. The full-machine case includes the
unchanged owned-player cloning and Value construction in addition to
message writing. Timings include allocation and destruction and exclude
network transport and latency. The corrected change-cache benchmark
alternates two room codes and commits every iteration; the same-cache
case repeatedly prepares a matching signature without committing.
The nine-pair corrected old/old control paired-median variation is
-2.0% to +1.1%.

Per-operation median nanoseconds from the confirmation trial, with paired
median elapsed-time reductions in both retained trials:

| Workload | Serde / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| Search lobby | 123.32 / 55.53 | 48.9% | 56.1% | 9/9 |
| Leave lobby | 133.16 / 61.02 | 53.8% | 54.9% | 9/9 |
| Generic empty machine envelope | 182.75 / 171.31 | 10.2% | 6.3% | 8/9 |
| Generic arbitrary ordered payload | 502.27 / 419.33 | 20.9% | 15.4% | 9/9 |
| Generic long escaped payload | 13822.83 / 12420.10 | 10.3% | 9.9% | 9/9 |
| Create, one player | 509.65 / 322.66 | 39.4% | 36.4% | 9/9 |
| Join, two players | 1891.68 / 1392.48 | 24.6% | 26.4% | 9/9 |
| Update, empty machine | 191.77 / 119.97 | 35.6% | 35.1% | 9/9 |
| Update, one player | 485.30 / 288.80 | 38.3% | 37.2% | 9/9 |
| Update, two players with stats | 1792.51 / 1374.30 | 25.9% | 25.0% | 9/9 |
| Update, arbitrary custom payload | 490.11 / 354.49 | 28.5% | 26.9% | 9/9 |
| Select song, defaults | 492.06 / 220.00 | 53.7% | 53.5% | 9/9 |
| Select song, typical | 515.14 / 233.27 | 54.1% | 54.3% | 9/9 |
| Select song, long escaped | 3391.15 / 2241.07 | 32.2% | 31.9% | 9/9 |
| Signature, empty machine | 537.75 / 127.10 | 76.9% | 76.8% | 9/9 |
| Signature, one player | 1141.88 / 300.66 | 75.1% | 74.7% | 9/9 |
| Signature, two players | 3854.19 / 1306.15 | 66.1% | 66.1% | 9/9 |
| Cache prepare, same signature | 2915.60 / 1268.20 | 57.4% | 57.3% | 9/9 |
| Cache prepare/commit, changed signature | 607.49 / 227.86 | 62.9% | 61.3% | 9/9 |
| Full machine construction + update | 8136.23 / 7766.27 | 5.1% | 6.1% | 9/9 |

All twenty workloads improved beyond the corrected control variation in
both retained trials, winning 357 of 360 paired measurements. The full
machine-update case includes the currently unchanged Value constructor,
which accounts for much of its remaining work; even with that cost,
elapsed time improved by 5.1% and 6.1%. The next migration can eliminate
that intermediate representation for the normal typed machine state.
These are local CPU timings on the measured hardware, not service latency.

Saved baseline source, harness, raw samples and executable:
`target/json-lobby-outbound-ab/old-lobbies.rs`, `control.csv` (initial),
`candidate-1.csv` (initial), `control-corrected.csv`, `candidate-2.csv`,
`final.csv`, `native.exe`.

```powershell
cargo build --release --offline --manifest-path target/json-lobby-outbound-ab/Cargo.toml --target-dir target/json-lobby-outbound-ab/build
& target/json-lobby-outbound-ab/build/release/lobby-outbound-ab.exe
cargo build --release --offline --manifest-path target/json-lobby-outbound-ab/Cargo.toml --target-dir target/json-lobby-outbound-ab/build --features native
& target/json-lobby-outbound-ab/build/release/lobby-outbound-ab.exe
```

## Validation

Five isolated outbound reference tests compare actual native writers to
the preceding ordered Serde definitions and verify exact compact/pretty
bytes, nested custom machine objects, all scalar types and numeric widths,
10,000 generated f64/integer variants, all control escapes, Unicode,
long strings, null player slots, all score and song-info optionals,
20,000 generated f32 patterns with widening, and cache transitions
(including insertion-order changes). The architecture guard confirms the
outbound writer no longer invokes Serde serialization or materializes
another Value tree. The isolated `lobby-outbound` feature does not change
the default reference suite or production dependencies.

- Locked offline workspace compilation and all 52 lobby application tests
  passed, including runtime cache parity, command routing, outbound wire
  shapes, custom hooks and unchanged inbound handling.
- Four targeted architecture boundary tests passed.
- Strict Clippy for `deadsync-online` is blocked by pre-existing warnings
  in its dependencies and, with `--no-deps`, 14 diagnostics in unrelated
  application files. Neither changed lobby file produced a diagnostic.
  These unrelated findings were not changed in this pass.
