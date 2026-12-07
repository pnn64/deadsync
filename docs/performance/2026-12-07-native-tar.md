# Native TAR metadata and payload reader

Baseline `d8ad14f18da2707272204964c51bc7f772fdeeee`, tar-rs 0.4.46.
The only production TAR consumer is the updater. New `deadlib-archive` owns archive framing and
metadata (TAR now, ZIP later); `deadlib-compress` retains compression.
The new crate uses only the standard library and has no normal, build or
development dependencies. The compatible header/extension semantics use
an MIT-licensed reference; its license is retained. The updater, root
and shell retain tar-rs only for independent tests and fixture generation.

## Implementation and preserved contract

- Parse and validate the uncompressed archive once in the entry discovery
  pass. Record owned paths, entry type, mode, logical size, physical byte
  range and the confirmed end position. Reuse that index on the second
  pass instead of re-reading and interpreting header metadata. The
  existing 64 MiB gzip replay budget and checkpoint resume remain intact.
- Support old, USTAR, GNU, GNU long-name/link and local PAX headers, GNU
  binary size fields, PAX size/path precedence, sparse metadata and
  extended sparse headers, zero terminators and clean aligned EOF. GNU
  sparse bodies are not interpreted as ordinary files. Use checked ranges,
  header checksums and real reads for skipped bytes; do not assume a seek
  beyond EOF is successful. Preserve the reference's diagnostics and
  platform-specific path decoding for the covered inputs.
- Reuse a 32 KiB skip buffer rather than constructing a fresh skip buffer
  for every entry. Reuse the same storage at 64 KiB in the payload-copy
  pass to reduce I/O calls and repeated buffer initialization. All bytes
  copied and written are still those in the validated regular-file range.
- Avoid allocating duplicate raw names and formatted prefix strings.
  Borrow validated relative paths when possible and reuse the output
  PathBuf. Preserve directory creation, file overwrite, permissions,
  non-regular-entry rejection and path validation, including error and
  staging order. Do not cache filesystem existence checks or weaken any
  installation policy. The native library does not automatically extract
  paths, links or devices; the updater remains responsible for that policy.

The first index-only candidate improved metadata-heavy traversal but
was neutral for site-of-use extraction. The retained candidate also
reuses the payload copy buffer and removes redundant path allocations.
The tradeoff is one compact index record per member in the first pass
instead of a name-only list; no additional archive-sized buffer is added.

## Performance

Rust 1.100.0, Windows x86-64 MSVC, Intel Xeon E5-2696 v4, release opt-level
3, fat LTO, static CRT, panic abort. Baseline tar-rs uses the actual
updater's feature configuration (default features disabled), with the
same native gzip replay reader as the candidate. The reference creates
identical TAR/GZIP inputs for both. Timings alternate order and make
outputs observable. Reduction is the median individual paired elapsed
ratio `100 * (1 - new / old)`; elapsed columns are separate trial-2
medians. Positive reduction means less execution time.

Fixtures: 214 actual asset files / 8,388,606 payload bytes (8,560,640
TAR bytes); the complete 1,492-file asset tree / 165,754,524 payload bytes
(166,931,968 TAR bytes); and 16,000 synthetic 31-byte text entries
(16,385,024 TAR bytes) to stress header-heavy workloads. The full asset
archive exceeds the gzip replay budget, so both implementations resume
past the same checkpoint. The raw test measures metadata traversal;
the gzip test measures both archive passes, including file-body reads
into a sink but no filesystem writes. Five old/old control pairs and
seven alternating old/native pairs in each retained trial.

| Workload | Old ms | Native ms | Control reduction | Trial 1 reduction | Trial 2 reduction | Faster pairs (trial 2) |
|---|---:|---:|---:|---:|---:|---:|
| raw-small | 8.721 | 5.767 | +1.96% | +34.80% | +34.49% | 7/7 |
| gzip-small | 55.006 | 55.008 | -0.61% | +0.73% | -0.19% | 3/7 |
| raw-full | 42.073 | 38.407 | -0.40% | +6.24% | +11.49% | 7/7 |
| gzip-full | 767.525 | 782.875 | +0.81% | +0.45% | -2.48% | 3/7 |
| raw-many | 152.262 | 27.621 | -4.34% | +81.62% | +81.85% | 7/7 |
| gzip-many | 72.668 | 20.636 | -1.40% | +73.20% | +71.50% | 7/7 |

Raw metadata traversal improved in every pair, particularly for many
small records. Two-pass gzip traversal for the header-heavy corpus
improved about 72%; real asset traversal is dominated by the unchanged
gzip decoder and is near parity (the second full-asset sink trial was
2.48% slower, while the first was 0.45% faster). This is not a claim of
an improvement in all decompression-only timings.

### Actual updater extraction, including filesystem writes

The harness extracts the exact old and new `extract_tar_gz` source
functions to fresh scratch staging directories on the same local
volume. The entire operation includes planning, replay, directory and
file creation, and file writes. Five first-trial and seven confirmation
pairs; cleanup is outside the timed region. Both destination trees were
compared byte-for-byte to every input asset. The initial three-pair
old/old extraction control had substantial host variation (small
-4.75%, full +11.57%), so the confirmation uses a fresh five-pair control.

| Workload | Old ms | Native ms | Control reduction | Trial 1 reduction | Trial 2 reduction | Faster pairs (trial 2) |
|---|---:|---:|---:|---:|---:|---:|
| extract-8388608 | 227.727 | 214.892 | -0.05% | +5.63% | +5.74% | 6/7 |
| extract-18446744073709551615 | 2419.625 | 2264.451 | -1.39% | +7.97% | +7.57% | 7/7 |

Actual complete extraction improves on both workloads in both trials,
with 12/12 full-tree pairs and 11/12 small-tree pairs faster. This is the
primary acceptance metric, not isolated header throughput. The final
implementation is retained.

## Validation

- The actual extraction reference harness compared 465 ordinary valid,
  truncated, damaged-checksum, corrupt-header and concatenated-member
  cases, including result/error messages and destination tree contents.
  All matched. Real asset trees match every file byte-for-byte.
- Six persistent independent native-reader tests in
  `crates/deadsync-updater/tests/native_tar.rs` cover legacy header types,
  Unicode paths and platform-specific invalid path decoding, GNU long
  names, local PAX size/path, fragmented reads, binary sizes, basic and
  extended sparse metadata, indexed payload replay, all truncations of
  the mixed-format fixture, and checksum failures.
- Updater's 187 library tests and two CLI integration tests passed, with
  the six reader tests also passing. Existing path, non-regular-entry,
  staging and journal behavior tests were retained.
- The six independent reader tests also passed on i686 Windows in the
  isolated reference harness. Workspace all-targets compilation and
  dependency-boundary checks passed. The native archive crate compiled
  for x86-64 Linux/FreeBSD, aarch64 Linux/macOS/Windows and i686 Windows.
  The locked normal dependency tree has no tar package usage; the lock
  retains only the existing test/reference dependencies.

## Reproduction

The independent comparison bundle is saved under `target/tar-ab`.
`src/old_extract.rs` and `src/new_extract.rs` are the actual updater
extraction functions before and after; `src/bin/traversal.rs`,
`src/bin/extraction.rs`, `src/bin/extraction_control.rs` and
`src/bin/tar_parity.rs` use the exact reference library. Raw samples
include `control-traversal.csv`, `control-extraction.csv`,
`control-extraction-2.csv`, `candidate-1-*.csv`, `candidate-2-*.csv`, and
`retained-*.csv`. From the repository root:

```powershell
cargo build --offline --release --manifest-path target/tar-ab/Cargo.toml --bin traversal --bin extraction --bin extraction_control --bin tar_parity
& target/tar-ab/target/release/traversal.exe 7
& target/tar-ab/target/release/extraction_control.exe 5
& target/tar-ab/target/release/extraction.exe 7
& target/tar-ab/target/release/tar_parity.exe
```
