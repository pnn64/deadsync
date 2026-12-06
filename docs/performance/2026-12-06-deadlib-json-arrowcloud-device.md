# Native ArrowCloud device-login JSON

The start and poll request and response schemas use dependency-free
`deadlib-serialize`, preserving camel-case field spellings, omitted
optional request fields, optional response fields, strict unsigned
intervals, required positional elements, and the exact lowercase unit
enum status (including the preceding externally tagged representation).
The existing session/poll/cancellation flow, status decisions, field
types, request URLs, headers and error handling are unchanged. All
fixtures are synthetic, and no real login or service request was made.

The initial typed writer allocated for even an empty request and was
slower on that case. The retained HTTP writer uses a reusable native
string-object scratch encoder and a 256-byte caller-owned stack buffer.
For unescaped strings fitting that capacity it produces the exact pretty
HTTP bytes with no heap allocation; missing optional fields do not emit
anything. The existing native string scanner identifies fields needing
escaping; those and larger inputs fall back to the complete pretty
writer with an output capacity hint. The caller holds the borrowed or
owned bytes until the synchronous POST completes. The shared network
helper sends those bytes without cloning them and uses the already
validated native bounded response reader; the generic POST helper
now also uses the native codec. No dependencies were added.

ArrowCloud-specific runtime JSON is now native. Its compatibility
leaderboard endpoint still consumes the separate GrooveStats schema,
which is outside this pass; the remaining Serde transport reader is
retained for other consumers.

## Release comparison

Baseline `ad762bb648f21690a82bf3ec00a24dfb7f8f57d5`, the actual previous device schemas and pretty
`send_json` wire representation, Serde 1.0.229, serde_json 1.0.154 with
float_roundtrip. Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO,
Intel Xeon E5-2696 v4, logical CPU 8. Representative short synthetic
fixture fields, absent/partial/full optionals, Unicode and long/escaped
request cases and the different reply states. Every pair checks exact
request bytes or complete decoded field/error equality before timing.

Timing includes the complete request encoding, including scratch creation
and consumption, or response decoding, result allocation and destruction.
The stream case compares the preceding Serde reader over an in-memory
stream to bounded buffering and native slice decoding, including the
buffer copy. The measurements describe local CPU work, not network
latency. Nine-pair old/old response control variation is between -5.1%
and +3.5%; the updated request boundary has a separate nine-pair control
between -2.4% and +3.1%.

Per-operation median nanoseconds from the confirmation trial, with paired
median reductions in both retained trials and confirmation wins:

| Workload | Serde / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| Start request, all fields absent | 59.06 / 18.04 | 67.4% | 69.1% | 9/9 |
| Start request, machine/client | 121.61 / 39.14 | 70.2% | 69.2% | 9/9 |
| Start request, all fields with Unicode | 174.26 / 54.70 | 67.6% | 67.0% | 9/9 |
| Start request, long escaped input | 882.98 / 506.63 | 42.4% | 43.1% | 9/9 |
| Poll request | 168.12 / 44.39 | 73.6% | 73.3% | 9/9 |
| Start response, complete fixture | 674.72 / 560.64 | 18.9% | 16.9% | 9/9 |
| Start response, optional interval absent | 541.85 / 420.86 | 20.7% | 19.4% | 9/9 |
| Start response, invalid interval | 973.20 / 852.50 | 13.4% | 11.2% | 9/9 |
| Poll reply, pending | 128.91 / 119.51 | 11.3% | 7.6% | 9/9 |
| Streamed poll reply, pending | 394.16 / 176.02 | 57.0% | 55.4% | 9/9 |
| Poll reply, consumed with dummy key | 212.90 / 179.41 | 22.5% | 15.1% | 9/9 |
| Poll reply, approved | 84.01 / 69.82 | 17.5% | 17.8% | 9/9 |
| Poll reply, cancelled | 83.13 / 71.37 | 17.6% | 14.5% | 9/9 |
| Poll reply, expired | 85.14 / 76.59 | 12.1% | 11.4% | 9/9 |
| Poll reply, externally tagged status | 126.72 / 122.54 | 9.9% | 6.0% | 8/9 |
| Poll reply, unknown status | 848.50 / 656.34 | 20.9% | 23.5% | 9/9 |

All sixteen workloads improved by median in both retained trials; trial
1 won every pair and trial 2 won every pair except one externally tagged
poll response. The tagged case is a relatively small gain (-9.9% and
-6.0% elapsed time), while all five request cases show large gains.
Performance claims are limited to this measured hardware/build.

The saved baseline schema and helper source, standalone benchmark
harness, raw samples and native executable are under
`target/json-arrowcloud-device-ab`:
`old-arrowcloud.rs`, `old-post-helper.rs`, `control.csv`,
`request-control.csv`, `candidate-1.csv`, `candidate-2.csv`,
`final.csv`, `native.exe`.

```powershell
cargo build --release --offline --manifest-path target/json-arrowcloud-device-ab/Cargo.toml --target-dir target/json-arrowcloud-device-ab/build
& target/json-arrowcloud-device-ab/build/release/arrowcloud-device-ab.exe
& target/json-arrowcloud-device-ab/build/release/arrowcloud-device-ab.exe request-only
cargo build --release --offline --manifest-path target/json-arrowcloud-device-ab/Cargo.toml --target-dir target/json-arrowcloud-device-ab/build --features native
& target/json-arrowcloud-device-ab/build/release/arrowcloud-device-ab.exe
```

## Validation

- Six isolated device reference tests compare the actual production codec
  to the preceding Serde definitions: compact and exact pretty request
  bytes for every optional combination, inline vs fallback paths,
  Unicode/escapes, required fields and optional intervals, positional
  forms, duplicate/unknown fields, all status variants, malformed
  prefixes and byte mutations, and exact error categories and positions.
- Thirteen earlier typed/ArrowCloud read reference tests also passed.
- All 70 ArrowCloud tests (including synthetic start/poll/cancellation
  session tests), 32 native serializer tests and 13 network tests passed.
- Locked offline workspace compilation, strict native serializer Clippy,
  zero-dependency graph check and metadata compilation for six Windows,
  Linux, FreeBSD and macOS targets passed.

```powershell
cargo test --locked --offline -p deadlib-serialize --lib --tests
cargo test --locked --offline -p deadlib-net --lib
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --test arrowcloud_device --test arrowcloud_read --test typed
cargo test --locked --offline -p deadsync-online --lib arrowcloud::tests
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
cargo tree --locked --offline -p deadlib-serialize
```
