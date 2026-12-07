# Native ZIP archive reader

Baseline `2d41582f9`, zip-rs 9.9.0, using the application's existing
`default-features = false, features = ["deflate-flate2-zlib-rs"]`
configuration. All three production owners (updater, shell, online)
use the optional ZIP module of `deadlib-archive`. ZIP and TAR retain
archive framing; the existing dependency-free `deadlib-compress` retains
DEFLATE and CRC32. The sole ZIP module dependency is that first-party
crate. No new third-party dependency, build dependency, or unsafe code is
introduced. The default TAR-only feature set still has no dependencies.
The reference ZIP package remains a dev-dependency for independent tests.

## Implementation and contract

- Buffer the central directory in bounded chunks. Read only metadata
  that consumers use; keep one owned raw filename per unique entry
  rather than duplicate copies, and preserve first-position/last-record
  duplicate semantics. Borrow UTF-8 names and decode CP437 only when
  needed; validate Info-ZIP Unicode path CRCs.
- Handle ordinary and ZIP64 end records, ZIP64 sizes/offsets and
  extensible sectors, comments, prepended archive data, stored and
  DEFLATE entries, data descriptors, Unix/DOS attributes, and raw reads.
  Encryption, split archives, and other compression methods remain
  unsupported. Use checked ranges and bounded readers. CRC and declared
  uncompressed size are checked as entries are read.
- Reuse one native decoder's Huffman-table storage, 64 KiB compressed
  input buffer, and 96 KiB output/history buffer across entries.
  Stream rather than allocating based on the claimed inflated size.
  Preserve underlying I/O errors, especially the online pack reader's
  range-transfer errors.
- Validate all updater local headers before writing any files. Reuse
  their offsets; avoid repeated payload seeks during the header pass,
  duplicate name strings, and formatted prefixes. Reuse a 64 KiB
  extraction buffer. Retain the existing extraction order and policy.
- Workshop uses the native reader's buffering rather than an additional
  seek-invalidated input buffer, and formats its pinned root prefix once.
  Its limits, progress/cancellation, output buffering, path policy,
  duplicate checks, and transactional install remain.
- The online pack HTTP range planner retains its independent strict
  metadata/range checks. Payload reads use the native archive over the
  same sparse/streaming reader, with the same known archive offset.
  Existing upstream-reference comparisons remain upstream comparisons.

The scope is the application's read-only stored/DEFLATE feature set, not
the complete zip-rs public API. Ordinary archive names and the existing
application path policies are covered by the tests. Ambiguous special
Windows namespace prefixes on non-Windows hosts are rejected rather than
reinterpreted; exhaustive compatibility with every malformed archive and
its diagnostic text is not claimed.

## Performance

Rust 1.100.0, Windows x86-64 MSVC, Intel Xeon E5-2696 v4, release
opt-level 3, fat LTO, static CRT, panic abort. Reference ZIP writer creates
identical archives for both readers. Warm filesystem cache, fresh
staging trees, cleanup and output verification outside the measured
region. Seven alternating old/native pairs, plus four old/old controls
on the original corpus. Elapsed columns are separate medians in ms;
reduction is the median paired `100 * (1 - native / old)`. All asset
files in each extracted tree were checked byte-for-byte.

Fixtures: small (214 files, 8,388,606 payload bytes, 8,563,723 ZIP bytes);
full (1,492 files, 165,754,524 payload bytes, 166,376,157 ZIP bytes);
stored (the same small files, 8,429,268 ZIP bytes); text (352 actual
Lua/INI/text/XML/JSON/chart/CSV assets, 1,259,102 payload bytes, 627,373
ZIP bytes); many (16,000 synthetic 31-byte stored entries). DEFLATE level
1 for the extraction corpus.

### Actual updater extraction (primary gate)

| Workload | Old ms | Native ms | Paired reduction | Faster pairs |
|---|---:|---:|---:|---:|
| Small DEFLATE | 246.937 | 224.617 | +9.18% | 7/7 |
| Full DEFLATE | 2827.642 | 2045.479 | +22.84% | 7/7 |
| Small stored | 208.029 | 191.907 | +8.21% | 7/7 |
| Text DEFLATE | 308.987 | 303.013 | +3.48% | 6/7 |

Old/old extraction control paired reductions were +1.27%, -2.86%,
and -0.34% for small, full and stored, respectively. The initial native
reader, without the extraction-loop improvements, reduced small extraction
time by 4.18% but regressed full extraction by 3.77%; that version is
not retained. The full-tree absolute timings varied with filesystem load;
all seven final full-tree pairs improved. The text extraction gain is
smaller and filesystem-dominated.

### Actual Workshop extraction

Exact prior and final extraction functions; same Cel and Metal noteskin
assets (69 files, 672,079 payload bytes), and ten copies of those assets
in distinct permitted customization directories. DEFLATE level 6.
Nine interleaved pairs and byte-for-byte verification.

| Workload | Old ms | Native ms | Paired reduction | Faster pairs |
|---|---:|---:|---:|---:|
| 69 files | 52.779 | 48.930 | +7.50% | 8/9 |
| 690 files | 500.267 | 475.869 | +5.17% | 8/9 |

### Metadata and payload reading

`index` constructs the archive and enumerates names from a File; `raw`
also opens every local header. Both repeat 50 times (10 for many).
`read` opens and reads each entry to a sink, including CRC; `vec` reads
each into a sized Vec, as in FFmpeg installer. `memindex` and
`memread` use a memory Cursor as a proxy for already-held pack ranges.
`bufread` uses the original 128 KiB buffered input shape.

| Workload | Old ms | Native ms | Paired reduction | Faster pairs |
|---|---:|---:|---:|---:|
| index-small | 64.607 | 6.456 | +90.32% | 7/7 |
| index-full | 436.708 | 30.818 | +92.88% | 7/7 |
| index-stored | 62.494 | 6.152 | +90.29% | 7/7 |
| index-many | 1004.925 | 61.146 | +93.90% | 7/7 |
| index-text | 100.773 | 7.607 | +92.49% | 7/7 |
| raw-small | 111.986 | 55.789 | +50.24% | 7/7 |
| raw-full | 803.309 | 388.129 | +52.45% | 7/7 |
| raw-many | 1679.840 | 741.000 | +55.80% | 7/7 |
| read-small | 31.860 | 26.891 | +14.50% | 7/7 |
| read-full | 636.024 | 553.486 | +11.86% | 7/7 |
| read-stored | 8.037 | 6.636 | +18.65% | 7/7 |
| read-many | 197.614 | 108.421 | +45.00% | 7/7 |
| read-text | 9.470 | 6.140 | +35.13% | 7/7 |
| vec-small | 44.263 | 33.769 | +23.97% | 7/7 |
| vec-full | 754.230 | 659.478 | +11.37% | 7/7 |
| vec-stored | 7.501 | 5.637 | +21.37% | 7/7 |
| vec-many | 204.492 | 110.428 | +45.40% | 7/7 |
| vec-text | 9.572 | 5.871 | +37.61% | 7/7 |
| memindex-small | 2.951 | 2.404 | +18.93% | 7/7 |
| memindex-full | 22.277 | 19.372 | +12.87% | 7/7 |
| memindex-stored | 2.700 | 2.274 | +16.53% | 7/7 |
| memindex-many | 48.718 | 48.901 | +1.23% | 4/7 |
| memindex-text | 4.666 | 3.755 | +18.24% | 7/7 |
| memread-small | 27.262 | 24.269 | +4.87% | 6/7 |
| memread-full | 533.341 | 511.822 | +4.75% | 5/7 |
| memread-stored | 0.893 | 0.967 | +0.49% | 4/7 |
| memread-many | 8.177 | 6.600 | +20.45% | 7/7 |
| memread-text | 4.828 | 3.110 | +35.59% | 7/7 |
| bufread-small | 39.222 | 38.903 | +0.27% | 4/7 |
| bufread-full | 639.690 | 643.795 | +0.65% | 4/7 |
| bufread-stored | 9.102 | 8.903 | +1.38% | 5/7 |
| bufread-many | 485.053 | 466.838 | +3.76% | 6/7 |
| bufread-text | 15.400 | 12.864 | +16.09% | 7/7 |

Small in-memory stored reads, very large memory-only indexes, and
most redundant-buffer input cases are near parity rather than
demonstrated improvements. Workshop no longer uses that redundant input
buffer. The retained implementation improves the actual local extraction
workloads, full payload reads, and File indexing. Network latency itself
is not benchmarked; the online tests exercise the real range and
streaming implementations.

## Validation

- Five independent reader tests in `crates/deadsync-updater/tests/native_zip.rs`
  compare names, raw and decoded bytes, ZIP64 and extensible-sector
  records, archive comments, prepended offsets, data descriptors, modes,
  CRC failure behavior, Unicode fields, empty entries, and random access
  against zip-rs. All pass on x86-64 and i686 Windows.
- The native DEFLATE scratch-reuse test independently generates streams
  with flate2 at four compression levels, including stored blocks,
  long repeated data, random bytes, empty data and fragmented reads.
  Input and output fragments range from one byte to 64 KiB; all match.
- All 45 compression library tests, 187 updater library tests, two
  updater CLI tests, six existing TAR tests, five new ZIP tests,
  564 online library tests (one pre-existing ignored), and five
  Workshop tests passed. Existing independent online partial-range,
  duplicate-name, ZIP64, CP437, CRC, cancellation and extraction tests
  were retained.
- The archive+compression crates compile for x86-64 Linux/FreeBSD,
  aarch64 Linux/macOS/Windows, and i686 Windows. TAR and ZIP architecture
  boundary tests passed. The locked normal DeadSync dependency graph has
  no zip-rs package; the lock retains it only as an independent test
  dependency. Workspace all-targets compilation passed. Windows x86-64 is
  the measured performance platform.

## Reproduction

The standalone independent comparison bundle lives under
`target/zip-ab`. `src/old.rs`, `src/new.rs`,
`src/old_workshop.rs`, and `src/new_workshop.rs` contain the corresponding
actual extraction functions. `control.csv`, `candidate.csv`,
`retained.csv`, and `workshop.csv` hold the individual raw pairs.

```powershell
cargo build --offline --release --manifest-path target/zip-ab/Cargo.toml --bin bench --bin workshop
& target/zip-ab/target/release/bench.exe 7
& target/zip-ab/target/release/workshop.exe 9
```
