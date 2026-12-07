# Native logging facade

Baseline `9f542d81b` (the logging sources were unchanged by the concurrent
native render-upload migration), log 0.4.35. The existing
`deadlib-log` now owns the process-wide native facade as well as its
formatter and sinks. It has no normal, development or build dependencies
and still forbids unsafe code.

All 34 other first-party runtime declarations of log are removed,
including the application. `deadlib-platform` retains the single
ecosystem compatibility edge to receive logs from wgpu, naga, ureq,
rustls and other external crates. Those records go to the very same
native Logger instance; the external facade is no longer used for
first-party record emission or enabled checks. Removing the adapter
would lose third-party diagnostics and is outside the migration.

## Contract

- The default global ceiling is Off, logger registration is once-only,
  and changing the ceiling does not replace the registered logger.
  Macros test the global ceiling before evaluating formatting arguments
  or target expressions. When the ceiling permits a record, its argument
  and target expressions are evaluated in the same order as log 0.4.35,
  even if the target is subsequently rejected. Formatting is deferred
  until the sink's filter accepts the record.
- Native log_enabled! tests both the live global ceiling and the
  registered target policy. The platform explicitly registers its
  immutable filter and its matching function pointer. Literal target
  and module-path call sites cache the five target decisions in one
  atomic byte after first use. They never cache an unregistered logger
  or a mutable custom logger. Global ceiling changes are still checked
  on every call; no per-target decision overrides the ceiling. Variable
  targets use the registered predicate directly and are not cached.
- Per-severity first-byte masks skip prefix comparisons when all rules
  with that initial byte agree with the default; otherwise the original
  descending-length prefix order and first-wins tie behavior apply.
  The protocol utility prefix remains suppressed at every severity.
- Direct startup diagnostic records bypass the global severity ceiling
  as before, but still pass the target filter. Native and external
  emissions share file context, timestamp and format buffers, output
  lock, write/flush policy, log rotation, file toggle and error handling.
  The optional bridge synchronizes both global max levels on every native
  level change, with a lock only on registration of the bridge or
  configuration changes (not on record/query paths).
- Native records contain only the severity, target and borrowed
  fmt::Arguments actually used by Deadsync. The five existing custom
  capture implementations were migrated to the native trait; none
  consumed the former module/file/line metadata. Default targets still
  use the caller's module path, and explicit target expressions are
  preserved. Third-party Records keep their existing adapter behavior.
- On emitted records, ordinary printable bytes are checked eight at a
  time using safe integer operations. The high bits of each word detect
  bytes below 0x20 and DEL; suspicious words use the exact old scalar
  predicate, including ASCII whitespace. The known printable timestamp
  and level prefix is skipped in this fast check. The original terminal
  control parser still sees the complete record on the exceptional path;
  UTF-8, control stripping, newlines and file annotations are unchanged.
  No buffering/flush policy change, asynchronous queue or dropped records
  is used for speed.

## Performance

Rust 1.100.0, x86_64-pc-windows-msvc, Intel Xeon E5-2696 v4,
opt-level 3, fat LTO, static CRT, panic abort. Three old/old control
pairs were collected before any production change. The old native
formatter + old ecosystem facade adapter are preserved in an independent
snapshot. Candidate measurements use the old and native macros, their
actual platform filter/formatter/sink implementations, and identical
writer behavior. Separate non-inlined per-case runners remove unrelated
register pressure from the initial multi-case runner. Additional three
old/old control pairs and seven alternating final pairs are pinned to
one logical CPU. All workloads observe results via black_box and
compare complete formatted output at fixed timestamps before timing.

Five globally disabled cases use 20 million calls per batch. Target
checks and rejected records use five million, ordinary accepted records
300,000, and long messages 60,000. Actual accepted records exercise
the logger mutex and synchronous write and flush calls with a
non-I/O memory sink. Inputs include module targets, explicit targets,
restricted targets, literal/format arguments, Unicode, ANSI, multiline
file context and long messages. The Unicode case is from an additional seven-pair run with actual Japanese,
accented Latin and emoji UTF-8 (the first runner had an ASCII console-encoding
substitution in that fixture). Literal policy caches are warm during
the steady-state query workload; first-use registration and cache
initialization are covered by correctness tests.

Median time per call, nanoseconds. Speedup = old/native median.
Geometric means of median paired ratios: globally disabled calls/checks **1.06x**; target/mixed enabled checks **1.81x**; target-rejected records **1.68x**; accepted records through formatting, locking, write and flush **1.25x**.

| Workload | Old ns | Native ns | Speedup | Faster pairs |
|---|---:|---:|---:|---:|
| disabled-trace | 0.361 | 0.385 | 0.94x | 1/7 |
| disabled-debug | 0.389 | 0.352 | 1.11x | 7/7 |
| disabled-dynamic | 0.415 | 0.355 | 1.17x | 7/7 |
| disabled-enabled-check | 0.516 | 0.495 | 1.04x | 4/7 |
| disabled-target-check | 0.630 | 0.627 | 1.00x | 5/7 |
| enabled-ordinary-check | 3.110 | 1.839 | 1.69x | 7/7 |
| filtered-wgpu-check | 4.815 | 1.718 | 2.80x | 7/7 |
| enabled-wgpu-check | 4.755 | 3.986 | 1.19x | 7/7 |
| filtered-protocol-check | 3.793 | 1.657 | 2.29x | 7/7 |
| filtered-wgpu-record | 11.233 | 6.970 | 1.61x | 7/7 |
| filtered-protocol-record | 10.209 | 5.982 | 1.71x | 7/7 |
| enabled-literal | 128.351 | 109.034 | 1.18x | 7/7 |
| enabled-formatted | 241.182 | 209.296 | 1.15x | 7/7 |
| enabled-wgpu | 157.895 | 131.918 | 1.20x | 7/7 |
| enabled-song | 217.541 | 189.964 | 1.15x | 7/7 |
| enabled-file-context | 248.419 | 199.573 | 1.24x | 7/7 |
| mixed-global-check | 2.207 | 2.194 | 1.01x | 3/7 |
| filtered-calloop-check | 4.434 | 1.666 | 2.66x | 7/7 |
| enabled-unicode | 226.605 | 172.392 | 1.31x | 7/7 |
| enabled-ansi | 432.733 | 400.731 | 1.08x | 7/7 |
| enabled-long | 699.312 | 405.765 | 1.72x | 7/7 |


The globally disabled gate is already extremely cheap. The native and
old constant/dynamic severity probes generate the same atomic load,
compare, set-condition and return instructions (only the global symbol
differs). The disabled trace loop differs by 0.024 ns/call, less than
one tenth of a CPU cycle and within the variation seen in the old/old
control, not a slower severity-check implementation. Mixed dynamic
checks are near parity; all target-filter-only queries and all emitted
record cases are faster in every retained pair. Slower experiments
with a large directive table, alternative direct filter dispatch,
a bitmask ceiling and inlined cached queries were rejected; the
retained version keeps the original machine-width severity test,
compact filter, static call-site cache and direct variable-target
predicate.

### Whole emitting path (actual TeeWriter)

15,000 complete startup-style dynamic records per batch using the
actual platform TeeWriter (stderr write and flush, optional live
file lock/write/flush). The previous TeeWriter source snapshot is
unchanged. Both sides dispatch through their corresponding global
facade; stderr is redirected directly to a file handle using cmd's
redirection, not a line-capturing wrapper. Each tee pair verifies the
complete ordered record bodies, exact lengths and record count
(timestamps can cross seconds). Three control and seven retained
alternating pairs; these I/O tests are not pinned. The direct I/O
measurement is dominated by OS writes, unlike the CPU-side benchmark.

| Workload | Old ns | Native ns | Speedup | Faster pairs |
|---|---:|---:|---:|---:|
| stderr | 5727.09 | 5618.11 | 1.019x | 6/7 |
| tee | 9817.37 | 9570.65 | 1.026x | 6/7 |


The I/O-bound old/old controls varied by roughly 3?4% in the median,
so the observed 2?3% wall-time improvement is treated as I/O parity,
not a proved filesystem speedup. The measurable improvements are in
the CPU work including dispatch, filtering and formatting. No whole
game FPS claim is made.

## Validation

- All 71 native logging/platform library and integration tests passed,
  including exhaustive single-byte and tail scan equivalence, filter
  overlap/precedence, env_logger formatting and calendar references,
  nested/concurrent file context, native/external macro differential
  coverage across all six ceilings and five severities, pre-registration
  behavior, evaluation order, mutable custom logger policies, shared
  file/stderr output, direct startup diagnostics, protocol suppression
  and concurrent ceiling synchronization.
- All 1,929 library tests for version, noteskin, config, input, gameplay,
  audio-stream and simfile passed, as did the version environment
  subprocess/captured-warning test and both focused live Lua
  trace/query logger integration tests.
- The locked workspace all-targets check passed.
- All five native logging tests passed in 32-bit Windows release.
  Cross-target compilation passed for i686 and aarch64 Windows,
  i586, x86-64 and aarch64 Linux, x86-64 FreeBSD, x86-64 and aarch64 macOS.
  The full platform bridge also cross-checks on i686 Windows and the
  Metal backend including platform logging on aarch64 macOS.
- All 245 applicable architecture tests passed, excluding the two
  pre-existing unrelated notefield assertions documented in previous
  migrations. The locked normal dependency tree contains just one
  first-party log edge (the external-library adapter) and the native
  logging crate has no dependencies.

## Reproduction

Local comparison bundle `target/log-facade-ab`, exact previous backend
snapshot `old-core`, CPU runner `src/main.rs`, actual writer
`src/tee.rs` and `src/bin/tee_facade.rs`. Raw old/old control
`control.csv`, additional `separate-control.csv`, experimental
`candidate1.csv` through `candidate17.csv`, retained
`final-retained.csv` and the corrected UTF-8 fixture run `unicode-final.csv`;
I/O controls/results `tee-direct-control.csv`
and `tee-direct-final.csv`. The initial Start-Process-captured I/O
runs were discarded due to wrapper overhead.

```powershell
cargo run --offline --release --manifest-path target/log-facade-ab/Cargo.toml --bin log-facade-ab -- 7
cargo test --offline --locked -p deadlib-log -p deadlib-platform --lib --tests
cargo check --offline --locked --workspace --all-targets
cargo tree --offline --locked --workspace -i log -e normal --depth 1
```
