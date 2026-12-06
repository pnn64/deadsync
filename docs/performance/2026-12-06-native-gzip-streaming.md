# Native streaming gzip and bounded two-pass replay

Baseline `ecf6f0bc4` (`perf(hash): replace rustc-hash with native Fx hashing`).
The remaining first-party runtime flate2 calls were the ITGmania profile
head/full-read fallback and the Unix updater's two-pass tar.gz reader.
The application used flate2 1.1.11 with zlib-rs 0.6.9, selected by the
existing ZIP dependencies. `deadlib-compress` has no normal or build
dependencies. The independent flate2 references and fixture encoders
remain development dependencies; ZIP and ureq still bring flate2
transitively. No ZIP format, tar validation, path policy, file
permissions, update journal, or download verification is changed.

## Implementation

- `gzip::read_prefix` uses contiguous native raw DEFLATE output, without
  the extra buffered reader, ring copies or zlib Adler checksum. It stops
  at the requested prefix; exactly filling a cap does not require a valid
  gzip trailer, while reaching the end before the cap validates CRC and
  ISIZE. The first-member/trailing-data, lossy UTF-8, malformed header,
  truncated DEFLATE/trailer and checksum diagnostics preserve the current
  application behavior. The existing fast whole-member decode remains
  unchanged for successful full reads and small profiles.
- `gzip::Reader` uses the existing streaming inflate state machine and a
  contiguous 32 KiB history plus 64 KiB chunk. Raw-vs-zlib framing is a
  compile-time choice; the existing PNG and zlib paths do not pay runtime
  checks for the new framing. Gzip CRC is accumulated before moving the
  history and validated when a read reaches the member end. The exact
  DEFLATE boundary excludes prefetched trailer bytes. No unsafe code is
  added.
- `gzip::ReplayReader` retains only bytes actually requested during tar's
  first entry-discovery pass, up to 64 MiB in the updater. At that boundary
  it saves a single decoder/checksum/history checkpoint. The second pass
  replays the cached prefix and resumes at that point, avoiding redundant
  decoding. If the first pass ends before the budget, the live decoder
  serves as the checkpoint. A cache allocation failure drops the optional
  cache and starts the second pass at the beginning. Memory overhead is
  bounded by the configured cache, two small reader states, and allocation
  overhead independent of decoded archive size; no full-archive buffer or
  temporary spool is required. The previous two tar parsing passes and
  validation/staging order remain; no speculative full gzip validation is
  added for tar input that stops at the end marker.

Candidates using a straight streaming replacement, forward seek skipping,
stored-block direct input spans, and read-ahead were measured and rejected
because they did not improve both tar workloads. A full materialization
experiment was faster but required memory proportional to archive size.
The bounded replay design removes actual redundant work, preserves the
existing two-pass structure, and improves both workloads.

## Measurements

Rust 1.100.0, Windows x86-64 MSVC, Intel Xeon E5-2696 v4, release opt-level
3, fat LTO, static CRT, panic abort. `target/flate2-ab` compares the old
and new caller source with pinned flate2 and zlib-rs. Four alternating
old/old control pairs, five first retained-candidate pairs, seven
confirmation pairs. Output checksums are observable; the differential
harness checks individual outputs. Positive reduction is less elapsed
time, measured as the median of paired ratios; elapsed medians are
separate medians from the confirmation trial.

Profile XML uses the existing ITGmania fixture expanded to 1, 100, 500,
5,000 and 25,000 unique song records (1,667 to 39,588,977 decoded bytes).
The cap used for GUID discovery in production is 256 KiB; caps of 1 and
17 exercise small-prefix latency. Whole reads and profiles smaller than
256 KiB already use the native fast path, so they should be neutral.

| Workload | Old ms | Native ms | Old/old control | Trial 1 reduction | Trial 2 reduction |
|---|---:|---:|---:|---:|---:|
| head-1-1 | 27.887 | 1.393 | +0.7% | +95.4% | +94.9% |
| head-1-17 | 28.516 | 2.240 | +3.0% | +93.0% | +92.1% |
| head-1-262144 | 26.116 | 27.972 | -2.7% | +0.1% | -1.8% |
| full-1 | 29.626 | 31.313 | +3.3% | -1.9% | -0.2% |
| head-100-1 | 26.906 | 1.108 | +0.2% | +95.6% | +95.8% |
| head-100-17 | 29.126 | 2.017 | -0.9% | +93.1% | +93.2% |
| head-100-262144 | 5.849 | 6.032 | -0.5% | +2.9% | -5.6% |
| full-100 | 4.533 | 4.126 | +3.2% | +2.2% | +6.9% |
| head-500-1 | 28.165 | 1.149 | +1.3% | +95.8% | +95.9% |
| head-500-17 | 30.375 | 2.185 | -0.0% | +93.3% | +92.6% |
| head-500-262144 | 7.679 | 4.678 | -3.6% | +39.0% | +39.7% |
| full-500 | 4.164 | 4.227 | -0.6% | -1.3% | -1.5% |
| head-5000-1 | 40.741 | 1.187 | +0.9% | +97.1% | +97.0% |
| head-5000-17 | 41.426 | 2.114 | +0.2% | +95.5% | +94.9% |
| head-5000-262144 | 8.836 | 5.177 | +4.7% | +43.1% | +42.7% |
| full-5000 | 7.054 | 7.032 | +1.3% | -0.4% | -0.6% |
| head-25000-1 | 38.071 | 1.124 | -1.3% | +96.4% | +97.1% |
| head-25000-17 | 44.613 | 2.094 | +0.1% | +95.1% | +95.3% |
| head-25000-262144 | 8.874 | 5.188 | -3.2% | +40.4% | +41.4% |
| full-25000 | 38.610 | 39.429 | -0.3% | -3.2% | -0.6% |

The actual 256 KiB read for larger profiles improves in both trials by
about 39-43%. Tiny prefixes avoid backend allocation and initialization.
The already-native whole decode path is unchanged; the small fluctuations
for whole and short-profile head reads are noisy, not a claimed gain.

The tar fixtures contain real repository assets, with a shared top-level
package directory, compressed by the reference encoder at its fast level.
The small subset contains 214 files / 8,388,606 bytes; the full tree
contains 1,492 files / 165,754,524 bytes. The traversal benchmark includes
both real tar passes, path handling and file-body reads into a sink.
The full tree exceeds the 64 MiB replay budget, exercising checkpoint
resume as well as cached replay.

| Workload | Old ms | Native ms | Old/old control | Trial 1 reduction | Trial 2 reduction |
|---|---:|---:|---:|---:|---:|
| tar-8388608 | 48.750 | 28.311 | +2.6% | +38.6% | +42.1% |
| tar-18446744073709551615 | 939.210 | 795.625 | -0.0% | +14.9% | +13.1% |

### Actual extraction including filesystem writes

The saved harness extracts the real old and new `extract_tar_gz` function
implementations to fresh scratch staging directories on the same local
volume. Five alternating pairs, cleanup outside the timed region, warm
source/filesystem caches. Both output trees were compared byte-for-byte
against every source file. All ten pairs were faster with native replay.

| Workload | Old ms | Native ms | Paired reduction | Faster pairs |
|---|---:|---:|---:|---:|
| extract-8388608 | 261.949 | 232.748 | +11.6% | 5/5 |
| extract-18446744073709551615 | 2665.002 | 2450.688 | +7.7% | 5/5 |

### Existing zlib/PNG inflate regression control

The standalone baseline crate is copied from the exact baseline revision;
51 real PNG IDAT streams (100,404,288 filtered bytes) are decoded via the
full API, normal streaming API and contiguous window API with 4 KiB output
chunks. All outputs match baseline byte-for-byte. Seven alternating
pairs per mode; all three modes are performance-neutral.

| Workload | Old ms | Native ms | Paired reduction | Faster pairs |
|---|---:|---:|---:|---:|
| zlib-full | 138.004 | 134.434 | +0.4% | 4/7 |
| zlib-stream | 159.091 | 159.537 | +0.7% | 5/7 |
| zlib-window | 112.173 | 113.111 | -0.3% | 2/7 |

## Correctness and dependency scope

- The independent zlib-rs reference comparison passed 26,872 mutated and
  truncated cases, with exact full-read results and error kind/message,
  capped prefix results, concatenated members, all four compression modes,
  and valid streaming reads at multiple sizes.
- The application reference backend is intentionally pinned in the
  importer/updater dev-only dependencies. The standalone alternative
  miniz_oxide backend has different acceptance/diagnostics for certain
  malformed streams; those backend-specific quirks are not the behavior
  of the shipped application. The native decoder follows the application's
  zlib-rs behavior rather than accepting corrupt stored-block framing
  merely because another backend accepts it.
- 465 independent old/new tar extraction cases match exact return values,
  normalized I/O diagnostics and destination trees, including ordinary
  truncated archives, checksum failures, and concatenated members.
- Permanent regression tests compare capped reads at body and trailer
  boundaries, arbitrary replay limits spanning history/checkpoint
  boundaries, single-member semantics, and deferred trailer errors.
- Existing importer and updater tests were retained, including the exact
  corruption reference tests and existing archive-policy tests.
- All 287 library tests passed (44 compression, 56 import, 187 updater).
  The four gzip tests also passed independently with the default alternate
  reference backend on x86-64 and i686 Windows.
- Workspace all-targets check and native dependency-boundary test passed.
  The native compression crate compiled for x86-64 Linux and FreeBSD,
  aarch64 Linux/macOS/Windows, and i686 Windows. Locked normal dependency
  tree lists flate2 only below ZIP and ureq.
- PNG regression suite: 185 passed, 0 failed, 21 ignored
  (the pre-existing opt-in oracle tests). Updater CLI integration: 2 passed.

## Reproduction

Saved scratch harness `target/flate2-ab` includes source of the old and
new callers, baseline compression crate, `src/bin/parity.rs`,
`src/bin/extraction.rs`, `src/bin/tar_parity.rs`, `src/bin/zlib_compare.rs`, `control.csv`,
`candidate-1.csv` through `candidate-5.csv`, `retained.csv`,
`extraction.csv` and `zlib.csv`. From the repository root:

```powershell
cargo build --offline --release --manifest-path target/flate2-ab/Cargo.toml --bin flate2-ab --bin extraction --bin parity --bin tar_parity --bin zlib_compare
& target/flate2-ab/target/release/flate2-ab.exe 7
& target/flate2-ab/target/release/extraction.exe 5
& target/flate2-ab/target/release/parity.exe
& target/flate2-ab/target/release/tar_parity.exe
& target/flate2-ab/target/release/zlib_compare.exe
```
