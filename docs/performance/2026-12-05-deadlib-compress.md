# Native compression

`deadlib-compress` owns the native DEFLATE and zlib code previously embedded in the PNG crate, along with IEEE CRC32, Adler32, and a gzip reader for in-memory members. It has zero normal or build dependencies. The PNG crate retains its zlib entry points and error types. ITGmania profile imports use the native gzip path for full reads and for bounded reads that fit inside the cap. The existing streaming reader handles larger prefixes and supplies the legacy diagnostics when native decoding fails.

The PNG encoder batches zero-residual rows and emits bitstream words directly into reserved storage. Its x86 path uses AVX2 and BMI2 when available. Adler32 processes 64-byte groups on AVX2, and the CRC32 path uses polynomial folding and reduction on PCLMULQDQ processors. The shared CRC32 took more time in the mixed-length movie seed control, so that caller uses `crc32fast`.

## Release comparison

The pinned baseline was `d878de3cf` with `flate2` 1.1.11, `zlib-rs` 0.6.9, and the PNG codec at that revision. Both implementations used Rust 1.100.0 on Windows x86-64, release optimization, fat LTO, and the workspace static CRT configuration. The harness pinned one logical CPU on an Intel Xeon E5-2696 v4, warmed the workloads, and alternated nine paired samples. Changes are median paired elapsed-time ratios. PNG inputs came from the repository artwork and noteskin assets, grouped by encoded file size. The held-out assets were disjoint from the tuning inputs.

| PNG workload | Small | Medium | Large |
| --- | ---: | ---: | ---: |
| Writer, tuning assets | −3.59% | −6.70% | −6.25% |
| Writer, held-out assets | −0.87% | −7.13% | −5.06% |
| Default artwork decode, tuning assets | +0.07% | −2.43% | −0.61% |
| Default artwork decode, held-out assets | −5.47% | +1.72% | +0.34% |

Buffered PNG encoding improved by 1.70–6.69% across the two asset sets. Buffered decoding ranged from 2.93% faster to 2.10% slower. Full streaming decode ranged from 2.37% faster to 3.72% slower. Some decode cases changed direction between runs.

| Gzip workload | Median reduction | Faster pairs |
| --- | ---: | ---: |
| Entire profile file to decoded text | 3.68–15.68% | 9/9 each |
| First 256 KiB from the two smaller profile files | 4.66–6.75% | 8/9 and 9/9 |

The gzip corpus scales the existing ITGmania XML test fixture to four sizes. File timings include opening, reading, decompressing, validating the member, and converting to text with warm OS file caches. Larger capped reads use the existing streaming path and varied around parity. The isolated 64 KiB Adler32 workload took 39.85% less time with nine faster pairs in the final checksum series.

## Verification

The A/B harness compares the decoded samples and requires byte-for-byte equality for buffered and streaming PNG encoding. It also checks the profile text against the prior readers. The tests cover malformed DEFLATE, checksum failures, truncation, optional gzip fields, concatenated members, partial reads, and non-UTF-8 profile text.

The compression, PNG, image I/O, and profile import suites passed 290 tests with the build's `zlib-rs` backend enabled. The application passed its all-targets check. The shared crate passed Clippy and compiled for 32-bit Windows, ARM64 Windows, x86-64 and ARM64 Linux, and ARM64 macOS.

The local measurement bundle and raw logs are under `target/deadlib-compress-ab`. Run from the repository root.

```powershell
python target/deadlib-compress-ab/prepare.py
cargo build --locked --offline --release --manifest-path target/deadlib-compress-ab/Cargo.toml
target/deadlib-compress-ab/target/release/compress-ab.exe 12
$env:COMPRESS_HELD_OUT = '1'
$env:COMPRESS_BENCH_FILTER = 'PNG'
target/deadlib-compress-ab/target/release/compress-ab.exe 12
```
