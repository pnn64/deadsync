# Native GrooveStats QR-login JSON

The GrooveStats QR-login WebSocket announcement and inbound message
classification now use dependency-free `deadlib-serialize`, completing
GrooveStats' runtime JSON migration. The transport, UUID generation,
worker cancellation and channel routing are unchanged. The classifier
preserves the preceding delivery/ignore behavior, including exact UUID
matching, optional and null fields, positional struct forms, accepted
player side values, whitespace-only key rejection, and the actual key
and username text when a message is accepted. Malformed messages remain
ignored. Fixtures and requests are synthetic; no service was contacted.

The previous announcement built a dynamic Serde Value object and then
serialized it. The production Cargo graph enables `serde_json/preserve_order`
through rssp, so the wire announcement has `event` before `data`. The
native writer preserves those exact bytes and only allocates its final
string, with the shared JSON string escape routine for every UUID value.
The reference workspace has a separate `groovestats-qr` feature enabling
that same Serde option for the QR test only. The default sorted reference
suite and production build graph remain unchanged by that test feature.

The native reader borrows ordinary event/UUID/key/username strings from
the incoming frame and only owns escaped strings or strings delivered to
the caller. The reusable `Decode` implementation for `Cow<'_, str>`
provides this behavior without changing the prior owned-string decoder.
The first native candidate was substantially faster on parsed frames
but not on the early malformed frame: the old and new parsers both
constructed an unused diagnostic. The retained classifier first rejects
frames whose first non-JSON-whitespace byte cannot be an object or
positional array. Such frames cannot generate a delivery in the original
classifier. Every potential delivery still goes through the complete
typed decoder and the unchanged matching/validation checks.

## Release comparison

Baseline `2abfaa347cdf2e1c67d58e113eca9c71dceae2`, preceding announcement
and classification functions, Serde 1.0.229 and serde_json 1.0.154
with `float_roundtrip` and `preserve_order` (indexmap 2.14.2, matching
the application's graph). Rust 1.100.0, Windows x86-64 MSVC, static CRT,
fat LTO, Intel Xeon E5-2696 v4, logical CPU 8. Before each pair the
harness compares the exact announcement bytes or complete delivery/ignore
effect. Timings include generating the outgoing string or decoding and
classifying the incoming string, output allocation and destruction.
They exclude actual socket transport/server latency.

The nine-pair old/old control paired median variation ranges from -1.8%
to +2.2% depending on workload. The ordered control is the relevant
baseline; the initial default-feature control is retained for comparison
but not used in acceptance. The escaped and large inputs are synthetic.

Per-operation median nanoseconds from the confirmation trial, with paired
median elapsed-time reductions in both retained trials:

| Workload | Serde / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| Announcement, empty UUID | 1340.04 / 86.73 | 93.6% | 93.5% | 9/9 |
| Announcement, short UUID | 1381.63 / 82.41 | 93.9% | 94.1% | 9/9 |
| Announcement, 32-byte UUID | 1485.24 / 80.82 | 94.7% | 94.7% | 9/9 |
| Announcement, escaped UUID | 1435.94 / 216.31 | 85.2% | 84.9% | 9/9 |
| Announcement, long escaped string | 26390.60 / 8451.40 | 68.7% | 68.4% | 9/9 |
| Matching delivery | 638.81 / 441.82 | 29.7% | 29.9% | 9/9 |
| Wrong UUID | 625.24 / 291.05 | 54.1% | 53.5% | 9/9 |
| Delivery without username | 524.58 / 327.85 | 37.4% | 38.1% | 9/9 |
| Delivery with escaped strings | 930.66 / 651.68 | 30.1% | 30.4% | 9/9 |
| Unrelated event | 320.86 / 167.11 | 49.0% | 47.8% | 9/9 |
| Empty key | 499.08 / 254.10 | 49.2% | 49.0% | 9/9 |
| Invalid side | 518.04 / 248.76 | 51.2% | 51.5% | 9/9 |
| Empty object | 434.21 / 291.54 | 33.1% | 32.4% | 9/9 |
| Envelope without data | 151.78 / 73.16 | 52.7% | 51.5% | 9/9 |
| Malformed early | 101.74 / 14.07 | 85.4% | 86.1% | 9/9 |
| Malformed late | 707.98 / 414.95 | 41.3% | 41.7% | 9/9 |
| Positional envelope | 526.18 / 320.60 | 41.5% | 39.8% | 9/9 |
| Large ignored frame | 1378.32 / 611.72 | 53.3% | 55.3% | 9/9 |

All eighteen workloads improved substantially in both retained trials,
winning all 324 paired measurements. The confirmation trial reduced
local elapsed time by 29.9% to 94.7%. Performance claims apply to this
measured hardware/build, not to socket or service latency.

The baseline source, standalone harness, raw samples and release
executable are under `target/json-groovestats-qr-ab`: `old-groovestats.rs`,
`control-ordered.csv`, `candidate-1.csv`, `candidate-2.csv`, `final.csv`,
`native.exe`.

```powershell
cargo build --release --offline --manifest-path target/json-groovestats-qr-ab/Cargo.toml --target-dir target/json-groovestats-qr-ab/build
& target/json-groovestats-qr-ab/build/release/groovestats-qr-ab.exe
cargo build --release --offline --manifest-path target/json-groovestats-qr-ab/Cargo.toml --target-dir target/json-groovestats-qr-ab/build --features native
& target/json-groovestats-qr-ab/build/release/groovestats-qr-ab.exe
```

## Validation

- Four isolated QR reference tests passed, comparing exact ordered
  announcement bytes for 3,000 generated strings and all ASCII controls,
  Unicode and long escaping, and complete classification effects for
  10,000 synthetic randomized messages, fixture prefixes and byte
  mutations, duplicate/unknown and null fields, positional forms,
  numeric bounds and depth. The native entry points remain used by
  the existing WebSocket worker.
- All 37 serializer tests passed, including the new borrowed/escaped
  Cow pointer/ownership and error-parity test. Clippy with warnings
  denied passed.
- The ordered QR suite was rerun locked; all 19 default-feature typed,
  GrooveStats read, submit-request and submit-response reference tests
  also passed.
- The normal serializer dependency graph remains empty. Serializer
  metadata compiled on aarch64 macOS/Windows/Linux, i686 Windows,
  x86-64 FreeBSD/Linux and native x86-64 Windows.
- The locked offline workspace check and all 80 GrooveStats application
  tests passed, including an exact announcement byte assertion.
