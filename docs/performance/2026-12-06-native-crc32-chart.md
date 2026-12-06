# Native CRC-32 for random background movies

The final direct first-party crc32fast consumer hashes the song directory
path to seed the deterministic random movie order. Baseline chart code
and native checksum from `e47055575b642cca0d3bc535b295b1d8d8a15f61`.
The workspace has a separate, unrelated pending render-core Serde change;
the benchmark imports only the native checksum crate and pinned
crc32fast 1.5.6.

The chart now calls deadlib-compress's reflected IEEE CRC-32 implementation.
The checksum does not acquire an external production dependency. When the
movie list has fewer than two elements there is no shuffle, so the hash
can be skipped entirely without changing the cycle. For other lists the
same CRC feeds the same shuffle and truncation algorithm.

## Optimization

The original native one-shot CRC reduced the 128-bit folded state and
then processed up to 15 trailing bytes serially. This is costly for the
short, variable-length song paths. The retained x86-64 one-shot kernel
folds every complete or masked leading block directly into the final
eight-byte remainder using precomputed polynomial powers. The leading
block collectively contributes the initial state and actual prefix
bytes; CRC linearity permits this even when a prefix is shorter than
four bytes. The rest of the data is read from the end in disjoint full
blocks; independent accumulator pairs hide the fold latency, and the
final Barrett reduction happens once. Aligned lengths up to 192 bytes
have compile-time block counts. Bounds of the native loads and table
indices are established by the 16..=256 dispatch range. PCLMULQDQ is
detected before entering the kernel; other x86 or non-x86 hardware
keeps the scalar fallback. The AArch64 path uses IEEE CRC instructions
when supported, not CRC32C. AArch64 was cross-checked, not timed.
The native streaming Crc32 state contract and the large x86 folding
algorithm are unchanged.

## Performance

Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO, Intel Xeon
E5-2696 v4, logical CPU 8. Benchmark corpus: 1,681 actual directory
paths under the user's local song library (UTF-8 byte lengths 47..137,
median 69), plus a distinct corpus of 256 Unicode/ASCII synthetic
paths of 48..260 bytes. Input paths stay local under ignored target.
Actual path buckets: below 80 bytes, 80..127 bytes, and at least 128
bytes (six real paths). Additional fixed lengths use varied input
alignment, from zero through 1 MiB. Allocation and path construction
are outside the timing boundary; each operation includes all checksum
dispatch, initialization and reduction. It does not represent a whole
gameplay start or the cost of loading a movie.

The prior native one-shot implementation was 52.6% slower than crc32fast
on real paths. Tested candidates included serial inverse-prefix padding,
parallel inverse-prefix padding, fixed-count unrolling, masked window
folds, direct byte-distance folds and final-eight-byte reduction.
Several apparently faster small kernels lost on integration because of
dispatch, bounds-check or code-layout effects. Retained production
implementation measured directly: three runs (16.1%, 10.9%, 10.9%
reductions on real paths), not just the scratch candidate. A dedicated
exact-16-byte dispatch was tried and rejected because it made the
actual mixed path corpus slower.

Nine alternating old/old pairs and nine alternating old/native pairs
per trial. Final control paired median range -4.4% to +6.2%.
Positive numbers mean lower elapsed time. The following table shows
final-trial median ns per call and paired median reductions. The last
column compares with the previous native checksum rather than crc32fast.

| Workload | Previous / native (ns) | Old/old | Native trials 1/2 | Versus prior native |
| --- | ---: | ---: | ---: | ---: |
| real-paths | 15.78 / 13.97 | +0.1% | +10.9% / +10.9% | +40.8% |
| held-paths | 20.86 / 16.91 | -0.2% | +16.3% / +17.1% | +31.9% |
| paths-short | 16.03 / 13.18 | -4.4% | +19.6% / +16.7% | +38.3% |
| paths-mid | 17.67 / 12.93 | +0.9% | +25.7% / +26.1% | +32.4% |
| paths-long | 16.31 / 13.89 | +0.3% | +17.0% / +14.7% | +18.1% |
| len-0 | 4.36 / 1.77 | +0.2% | +53.5% / +57.3% | -7.6% |
| len-1 | 5.05 / 2.86 | +0.1% | +42.8% / +45.5% | +1.0% |
| len-3 | 6.23 / 5.25 | +0.9% | +10.1% / +15.8% | +6.1% |
| len-7 | 9.13 / 7.98 | -1.2% | +16.7% / +16.3% | -3.9% |
| len-8 | 7.53 / 5.62 | +1.6% | +22.0% / +21.8% | -3.7% |
| len-11 | 9.92 / 9.72 | -0.6% | +8.5% / +0.8% | -2.6% |
| len-15 | 13.00 / 12.03 | -0.6% | +15.9% / +8.5% | -2.7% |
| len-16 | 6.35 / 6.78 | +0.6% | -9.0% / -7.0% | -9.3% |
| len-17 | 9.00 / 8.15 | -0.2% | +5.4% / +9.6% | -10.8% |
| len-24 | 9.18 / 8.81 | +0.8% | +8.4% / +9.4% | +24.1% |
| len-31 | 9.16 / 9.34 | -1.1% | -2.3% / -1.6% | +49.8% |
| len-32 | 8.68 / 8.66 | -1.0% | -0.3% / -0.8% | -4.5% |
| len-47 | 10.72 / 10.26 | +0.9% | +1.2% / +2.7% | +48.4% |
| len-63 | 11.92 / 11.34 | -2.5% | +12.3% / +4.8% | +48.4% |
| len-64 | 10.76 / 9.44 | -0.7% | +9.6% / +13.9% | +4.3% |
| len-65 | 13.48 / 11.01 | -0.3% | +17.8% / +18.9% | -5.6% |
| len-80 | 12.25 / 9.80 | +0.7% | +15.7% / +20.3% | +5.4% |
| len-95 | 15.30 / 12.88 | -0.0% | +25.4% / +19.1% | +51.4% |
| len-96 | 14.41 / 11.64 | -2.6% | +20.6% / +17.7% | +0.6% |
| len-112 | 17.04 / 12.20 | -1.5% | +29.5% / +25.2% | +10.0% |
| len-127 | 21.02 / 14.11 | -0.1% | +32.4% / +32.9% | +52.7% |
| len-128 | 14.22 / 13.78 | -0.1% | -1.8% / +3.1% | -0.9% |
| len-129 | 16.50 / 14.26 | -3.1% | +16.3% / +15.4% | -4.1% |
| len-160 | 17.86 / 15.00 | -0.2% | +14.6% / +17.4% | +8.0% |
| len-192 | 16.79 / 17.05 | +6.2% | -1.4% / -3.6% | -3.1% |
| len-255 | 29.58 / 23.19 | -1.8% | +31.1% / +22.7% | +45.3% |
| len-256 | 20.68 / 22.01 | -0.2% | +1.3% / -5.5% | -5.8% |
| len-512 | 35.40 / 36.91 | +0.7% | +3.5% / -3.0% | -0.0% |
| len-1024 | 66.58 / 67.08 | +1.9% | -10.8% / -0.8% | +0.6% |
| len-4096 | 262.24 / 267.32 | +0.8% | +0.5% / -3.3% | -0.2% |
| len-65536 | 3985.16 / 4008.98 | +2.4% | +3.4% / +0.7% | -0.4% |
| len-1048576 | 63825.00 / 66901.56 | +0.5% | +3.8% / -3.1% | +5.2% |

The real and held-out path workloads and every real-path bucket improved
in both retained trials. Larger bulk inputs are approximately at parity
with the previous native implementation. The exact 16-byte case remains
roughly 0.4 ns slower than crc32fast in the final mixed harness, and
several fixed/bulk cases fluctuate around parity. They are shown above:
the retained optimization targets the actual variable-length directory
path workload rather than claiming every micro-size is faster. No
alternate dedicated 16-byte path was retained because it regressed
that primary workload.

Streaming comparison against the previously native Crc32 implementation,
64 KiB message, nine paired interleaved samples, microseconds per message:

| Fragment bytes | Prior / current (us) | Paired reduction |
| --- | ---: | ---: |
| 1 | 193.63 / 192.47 | -0.1% |
| 4 | 67.70 / 68.26 | -3.5% |
| 16 | 37.10 / 36.71 | -2.3% |
| 31 | 58.11 / 59.77 | -3.5% |
| 128 | 9.40 / 9.25 | +1.6% |
| 1024 | 4.85 / 4.85 | +1.7% |
| 4096 | 4.96 / 4.24 | +4.6% |

The previous streaming kernel has no significant measured regression;
its results fluctuate around parity with the tiny bookkeeping and
code-layout differences.

Saved release baseline source, candidate harnesses, executable and
samples in `target/crc32fast-ab`. Representative files:
`checksum-baseline.rs`, `x86-baseline.rs`, `native-existing.csv`,
`control-final.csv`, `final-1.csv`, `final-2.csv`,
`retained-before-hash16.csv`, `retained-vs-native.csv`,
`hash16-1.csv` and `hash16-2.csv` (rejected dedicated dispatch).
The harness uses the native crate itself, with pinned crc32fast as an
independent comparison; the old-native feature imports the actual
saved native source.

## Validation

- All 131,104 generated length/offset pairs (0..4096 bytes, offsets
  0..31), real seed paths and held-out paths match crc32fast exactly.
- New permanent independent bitwise/streaming checks cover short,
  medium, unaligned and large inputs; random movie fixtures preserve
  exact prior orders for empty, ASCII, Unicode and aligned long seeds
  and the unchanged singleton behavior.
- Compression, PNG and chart suites: 265 passed, zero failed,
  21 existing external-oracle or opt-in tests ignored.
- Offline locked workspace checking with all targets passed, as did
  two targeted architecture-boundary tests. Native compress lib
  cross-checks passed for AArch64 Windows, macOS and Linux, and
  32-bit Windows. Only x86-64 Windows runtime was measured.
- The chart no longer directly depends on crc32fast and
  deadlib-compress has zero normal dependencies. crc32fast remains
  transitive through flate2 and zip and in the independent PNG fuzz
  oracle; eliminating those third-party paths is a separate
  compression/archive migration.
