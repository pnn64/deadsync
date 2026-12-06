# Native GrooveStats session and leaderboard JSON

GrooveStats and BoogieStats new-session and leaderboard responses now use
`deadlib-serialize` directly. The ArrowCloud legacy compatibility route
shares the same leaderboard reader. The schema preserves required session
fields, defaulted leaderboard fields, optional players/events, rank width,
exact scores, camel-case/renamed fields, ignored fields, duplicate errors,
and the preceding positional representation. Existing response-to-game
conversions, service URLs, headers, status mapping and body limits are
unchanged. No real service requests were made.

Leaderboard ranks use the existing native short unsigned-integer reader.
The initial migration improved populated boards but a compact empty
response was effectively tied. A first empty-object shortcut improved the
root, but an empty player was still too close to measurement noise. The
retained opt-in schema shortcut also handles an empty player, returning
its field defaults without constructing or invoking the map visitor.
Other object spellings, positional forms and invalid values still use
the normal typed visitor; the shortcut preserves nesting limits. This is
not a change to the accepted JSON grammar.

All production uses of the network JSON body helper now use the native
bounded reader. The GrooveStats submit response is separately decoded
from its text body and still uses Serde. `deadlib-net` no longer has a
direct runtime Serde dependency or enables ureq's JSON feature in the normal
graph; its old reader and feature remain
available only to differential tests. Other crates and dependencies may
still use Serde. The shared `LeaderboardApiEntry` keeps its Serde derive
for the not-yet-migrated GrooveStats submit response, alongside its native
implementation. No dependencies were added to `deadlib-serialize`.

## Release comparison

Baseline `9f4a4d2238883b47869c4c3e3906cf5febdee002`, actual preceding DTOs,
Serde 1.0.229, serde_json 1.0.154 with `float_roundtrip`. Rust 1.100.0,
Windows x86-64 MSVC, static CRT, fat LTO, Intel Xeon E5-2696 v4, pinned to
logical CPU 8. The fixtures use the existing session/leaderboard shapes,
with generated boards of 7, 100 and 500 rows **per board** across GS, EX,
RPG and ITL, including Unicode, optional fields and unknown values.
Before every pair, field equality (including exact f64 bits) and error
text are checked. Timings include parsing, allocation and destruction of
the returned DTOs. The streaming case includes the native buffer copy
and compares against the previous Serde stream visitor using an in-memory
reader, not remote service latency. The nine-pair old/old control paired
median variation ranges from -4.2% to +2.7% depending on workload.

Per-operation median elapsed nanoseconds from the confirmation trial, with
paired median elapsed-time reductions in both retained trials:

| Workload | Serde / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| Session, successful | 305.20 / 215.78 | 27.1% | 25.5% | 9/9 |
| Session, offline with extra fields | 358.11 / 267.95 | 23.7% | 25.4% | 9/9 |
| Session, invalid missing field | 641.23 / 457.24 | 27.8% | 27.4% | 9/9 |
| Leaderboard, empty object | 45.36 / 27.26 | 41.4% | 39.5% | 9/9 |
| Leaderboard, null player | 93.75 / 76.81 | 18.8% | 19.8% | 9/9 |
| Leaderboard, default player | 126.06 / 94.02 | 24.4% | 25.2% | 9/9 |
| Leaderboard, representative four-pane fixture | 2497.70 / 1956.53 | 21.5% | 22.2% | 9/9 |
| Leaderboard, invalid rank | 866.20 / 554.97 | 36.1% | 36.3% | 9/9 |
| Leaderboard, 28 rows | 19986.00 / 14629.45 | 23.9% | 27.1% | 9/9 |
| Leaderboard, 400 rows | 279098.50 / 201741.88 | 24.1% | 27.0% | 9/9 |
| Leaderboard, 2,000 rows | 1433662.00 / 1057438.00 | 24.4% | 25.0% | 9/9 |
| Leaderboard, 2,000 rows streamed | 1628146.67 / 1100793.33 | 37.0% | 33.1% | 9/9 |

All twelve workloads improved beyond the measured control variation in
both retained trials, winning all 216 paired measurements. The native
version reduced elapsed time by 19.8% to 39.5% in the confirmation trial.
The results apply to the measured hardware/build, and not to remote
request latency.

The saved baseline source, standalone benchmark harness, raw samples and
release executable are under `target/json-groovestats-read-ab`:
`old-groovestats.rs`, `control.csv`, `candidate-1.csv`, `candidate-2.csv`,
`candidate-3.csv`, `final.csv`, `native.exe`.

```powershell
cargo build --release --offline --manifest-path target/json-groovestats-read-ab/Cargo.toml --target-dir target/json-groovestats-read-ab/build
& target/json-groovestats-read-ab/build/release/groovestats-read-ab.exe
cargo build --release --offline --manifest-path target/json-groovestats-read-ab/Cargo.toml --target-dir target/json-groovestats-read-ab/build --features native
& target/json-groovestats-read-ab/build/release/groovestats-read-ab.exe
```

## Validation

- Four isolated GrooveStats tests compare actual production decoders to
  the pinned preceding Serde definitions: session/pane/event fields,
  positional and default behavior, unknown/duplicate keys, numeric
  boundaries, 10,000 generated float bit patterns, every tested fixture
  prefix, byte mutations including invalid UTF-8, depth limits and error
  text/category/position. The shared entry's legacy submit deserialization
  also matches the same reference.
- Eight existing typed differential tests passed.
- All 33 `deadlib-serialize` tests passed, including the compact-empty
  path vs full visitor at the recursion boundary; Clippy is clean with
  warnings denied.
- All 13 `deadlib-net` tests passed, including buffered/streamed body
  diagnostics, limit enforcement and read errors.
- Dependency and network-boundary architecture checks passed. The
  serializer compiled for aarch64 macOS/Windows/Linux, i686 Windows,
  x86-64 FreeBSD and x86-64 Linux in addition to the native x86-64 build.
- Locked offline workspace check and all 80 GrooveStats application tests
  passed, including session status mapping, leaderboards, score import,
  submit compatibility and ArrowCloud pane ordering. The normal Cargo
  dependency graph confirms the removal of direct runtime Serde from
  `deadlib-net` and of `ureq/json` from the application.
