# Native logging backend

Baseline `64b1e05c2`, env_logger 0.11.12 (the version resolved by the
existing lockfile), log 0.4.35, env_filter 2.1.0, jiff 1.1.0 and
anstream 1.0.0. The sole runtime env_logger consumer was
deadlib-platform's logging module.

The reusable backend now lives in `deadlib-log`, with no dependencies
(normal, development or build), no unsafe code, and no new runtime
third-party dependencies. The platform integration still implements the
existing log facade so third-party records and all runtime log-level
changes remain connected to the same logger. Replacing that facade itself
is not part of this migration. Local filesystem rotation and local-time
startup reports remain owned by deadlib-platform.

## Preserved contract and implementation

- Keep the application-configured global max level and the exact
  longest-prefix per-target filters. Consolidate the same-level redundant
  wgpu/ureq sub-prefixes. The protocol-utility override is Off at every
  severity, before formatting or any output; it is not weakened.
  `env_logger::builder()` did not read RUST_LOG or RUST_LOG_STYLE in the
  original path, and the replacement does not introduce new environment
  policy.
- Use a compact first-byte filter bitset, constant prefixes, and a
  statically specialized policy type at the facade boundary.
- Preserve the UTC whole-second header, padded severity, optional target,
  multiline indentation, ANSI stripping and file-context annotation.
  With a file context the original formatter used an empty suffix,
  replacing embedded newlines with four spaces; this is preserved.
  Use native Gregorian date arithmetic and retain a timestamp byte cache
  per thread. SystemTime is checked on each accepted record, including
  backwards clock changes, with conversion repeated only on a changed
  second.
- Format into a single reusable per-thread buffer; eliminate the separate
  adapted-buffer allocation. For printable UTF-8 no terminal parser is
  needed. The exceptional path uses precombined VT state transitions
  (MIT-attributed anstyle-parse table) to compact printable runs in place.
  No terminal controls are executed. Nested formatting has independent
  scratch storage, and file context remains scoped to the calling thread.
- Keep the synchronous sink lock and per-record write and flush semantics.
  No asynchronous queue, dropped records, changed durability policy,
  batching, or modified I/O error handling is used for a speed gain.
  Existing TeeWriter, rotation, file toggling, startup report and
  facade-wide severity behavior remain intact. Explicit facade flush
  stays a no-op because each accepted record is already flushed.

The native crate is deliberately independent of log and chrono. The
platform still uses those existing dependencies for compatibility with
external log producers and local-time policies respectively. The old
backend and its timestamp implementation are dev-only reference
dependencies; no env_logger, env_filter, jiff or anstream package
remains in the normal workspace dependency graph.

## Performance

Rust 1.100.0, Windows x86-64 MSVC, Intel Xeon E5-2696 v4, release
opt-level 3, fat LTO, static CRT, panic abort. Three alternating
old/old control pairs before the code change; seven alternating
old/native pairs for the initial and retained candidates. Reference
configuration, text, level, context, output sizes and write/flush
counts are identical. The harness uses the actual original platform
formatter and filter, and actual new facade adapter. Values in the
tables are median nanoseconds per operation; paired reduction is
median `100 * (1 - native / old)`.

Metadata-only enabled checks use two million iterations per batch;
filtered records one million. Accepted record cases use 100,000 each,
except long messages (25,000). The in-memory sink observes the bytes
and accounts for writes and flushes through identical counters. Dynamic
messages include runtime format arguments; the long fixture includes
building the same 24-repeat message in both implementations. The file
case writes 10,000 complete dynamic messages to a real File.

| Workload | Old ns | Native ns | Paired reduction | Faster pairs |
|---|---:|---:|---:|---:|
| enabled-normal | 38.32 | 1.29 | +96.61% | 7/7 |
| enabled-restricted | 18.05 | 3.29 | +81.78% | 7/7 |
| filtered | 21.93 | 12.35 | +43.80% | 7/7 |
| filtered-secret | 12.06 | 11.88 | +0.20% | 4/7 |
| literal | 782.14 | 166.90 | +78.59% | 7/7 |
| dynamic | 1009.52 | 289.96 | +71.66% | 7/7 |
| multiline | 1206.22 | 299.13 | +75.20% | 7/7 |
| unicode | 1037.92 | 239.06 | +77.45% | 7/7 |
| style | 825.29 | 430.89 | +47.58% | 7/7 |
| context | 1063.30 | 322.15 | +68.86% | 7/7 |
| long | 3720.16 | 1119.35 | +70.21% | 7/7 |
| file-dynamic | 5554.33 | 4555.17 | +18.99% | 7/7 |

The initial native candidate retained a runtime Filter value. Static
specialization materially improved restricted-target metadata checks
(17.70% reduction in the first candidate, 81.78% in the retained one).
The always-suppressed protocol utility prefix is near parity, rather
than a demonstrated speedup; it never emits any bytes. All emitted
record cases and ordinary filtered/metadata cases improve in every
retained pair. Controls have roughly -5.32% to +3.29% paired variation.

### Actual application TeeWriter (primary end-to-end gate)

The second harness copies the unchanged application TeeWriter including
its stderr, file lock, file enable flag, and per-record flushes. It
writes 15,000 actual dynamic startup-style records per batch.
Stderr is redirected directly to a real file handle, avoiding a
PowerShell wrapper's line-by-line capture cost and avoiding visible
terminal spam. File logging is enabled for the tee case and disabled
for the console case. Both cases include setup of the sink and logger.
The live log file length is checked for every tee pair. Three old/old
control pairs and seven alternating retained pairs run without other
benchmarks or compilation.

| Workload | Old ns | Native ns | Paired reduction | Faster pairs |
|---|---:|---:|---:|---:|
| stderr only | 8126.25 | 6645.26 | +18.40% | 7/7 |
| stderr + log file | 12488.47 | 11064.28 | +11.82% | 7/7 |

The direct-output old/old control reductions were -0.17% (stderr)
and -0.16% (tee). This measures the whole emitting path, including
both OS writes, not merely timestamp or formatting kernels. Visible
terminal rendering and other operating systems were not benchmarked.

## Validation

- The native core's two library tests and all 39 platform library tests,
  two deadline tests, 22 frame pacing tests, and two runtime logging
  integration tests pass.
- Independent env_logger comparisons cover every configured prefix
  at every severity; all five levels; empty and Unicode targets;
  multiline/empty/Unicode/control/color messages; deterministic text
  mixtures; context annotation and output write/flush counts.
- Over 3,000 whole-second timestamp comparisons with jiff include
  UTC calendar/leap boundaries, pre-epoch timestamps, range boundaries,
  fractional times and arbitrary clock changes.
- Nested and concurrent scopes, unwinding, reentrant Display logging,
  and 400 records across four threads are checked. A subprocess uses
  the actual platform init/tee path to verify the global level,
  direct startup records, suppressed targets, rotating the old file,
  disabling/re-enabling file output, and matching stderr/log contents.
- The architecture guard and locked dependency tree confirm zero
  dependencies in deadlib-log and no third-party env_logger backend in
  normal builds. Locked workspace all-targets compilation passed. The
  native crate also compiled for x86-64 Linux/FreeBSD, aarch64
  Linux/macOS/Windows, and i686 Windows.

## Reproduction

Comparison bundle: `target/log-ab`. The original and final facade
paths are in `src/old.rs` and `src/new.rs`.
`src/main.rs` is the in-memory/single-file harness and
`src/bin/tee_bench.rs` uses the exact TeeWriter snapshot in
`src/tee.rs`. Raw samples: `control.csv`, `candidate.csv`,
`retained.csv`, `tee-direct-control.csv`, and `tee-direct-retained.csv`.

```powershell
cargo run --offline --release --manifest-path target/log-ab/Cargo.toml --bin log-ab -- 7
cargo build --offline --release --manifest-path target/log-ab/Cargo.toml --bin tee_bench
cmd.exe /d /c "target\log-ab\target\release\tee_bench.exe 3 control > target\log-ab\tee-direct-control.csv 2> target\log-ab\tee-direct-control-stderr.log"
cmd.exe /d /c "target\log-ab\target\release\tee_bench.exe 7 > target\log-ab\tee-direct-retained.csv 2> target\log-ab\tee-direct-retained-stderr.log"
```
