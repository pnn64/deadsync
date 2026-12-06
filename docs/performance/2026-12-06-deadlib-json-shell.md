# Native shell persistence: coin bookkeeping and sync-analysis cache

The local coin-accounting and null-or-die sync-analysis cache now use native
`deadlib-serialize` wire schemas. This stage does not change the cache version,
file sizes/limits, validation, plot eviction, source fingerprints, offset
calculation, failure behavior, or atomic replacement procedure. Existing
`plot`/`curve` aliases and defaults are accepted on reads, including the legacy
single-plot slot; writes still omit that slot. Native paths that cannot be
represented as Unicode still produce the original serialization error rather
than modifying the cache key. Bookkeeping retains its four required integer
fields, field order and exact pretty JSON, and falls back to zero on a corrupt
or missing file. Serde remains in the shell for other diagnostic formats.

The native schema macro now supports several spellings of one field with a
shared duplicate-detection slot. Fallible compact JSON appends reuse the same
buffer and roll back on failure; the cache uses this when oversized payloads
must drop older plots. The initial capacity estimate avoids repeated growth
of the multi-megabyte spectrogram output, with the estimate bounded to 64 MiB.

For typed f64s, the decimal scanner already knows the significand and decimal
exponent. Previously, long mantissas requiring more than 53 bits entered the
standard parser, rescanning the token. The new bounded path multiplies by a
normalized truncated reciprocal of a power of ten, then rounds the integer
product. The exact value lies between the product and product + mantissa;
when that interval touches a rounding midpoint the full exact parser remains
in use. It only applies to non-overflowed magnitudes above 2^53 and negative
exponents from -1 to -19. No approximate floating-point conversion is allowed.
The dynamic JSON and typed integral parsing paths are unchanged. A trial with
integer division was slower on dense plots and was rejected.

## Release benchmarks

Baseline: `7e2c002fc9d52b61b7159dc565087f4b88351355`, exact preceding Serde
schemas and JSON code, Serde 1.0.229, serde_json 1.0.154 with `float_roundtrip`.
Rust 1.100.0, Windows x86-64 MSVC, static CRT, release fat LTO, Intel Xeon
E5-2696 v4, logical CPU 8. Both codecs produced identical canonical output
before timing. Allocation and destruction are included. Timed order alternates
by pair. The old/old control used five pairs; the retained implementation
was measured twice, with nine and seven pairs. Reported percentages are
paired median elapsed-time changes (negative is faster).

The input is the real local `target/debug/cache/null-or-die-sync.json`,
23,650,859 bytes, one analysis entry and one complete plot with 1,258,008
f64 values. Entry-only cases clone the real stamp/options/result shapes with
unique generated paths. The small plot uses the original values and 552
columns, reduced to 4 frequency, 8 digest and 8 post-kernel rows. Bookkeeping
uses synthetic normal and max-u64 counters. No real coin totals were used.

| Workload | Decode (trials 1 / 2) | Encode (trials 1 / 2) |
| --- | ---: | ---: |
| Empty cache | -20.4% / -22.0% | -26.9% / -26.8% |
| 1 entry | -25.6% / -26.9% | -34.5% / -38.2% |
| 64 entries | -15.2% / -16.0% | -27.8% / -25.4% |
| 512 entries | -13.4% / -18.2% | -31.4% / -30.6% |
| 4096 entries | -15.5% / -13.1% | -32.5% / -33.3% |
| Small plot | -12.2% / -6.9% | -1.9% / -2.0% |
| Real full plot | -9.6% / -10.7% | -32.5% / -32.1% |
| Ordinary bookkeeping | -22.9% / -25.8% | -31.8% / -17.4% |
| Max counters | -16.4% / -12.0% | -13.0% / -12.8% |

All codec medians improved in both retained trials. Small plot encoding is
close to measurement noise (old/old control -1.7%); no material speedup is
claimed for it. Other cases have greater gains, with the real cache encoding
improving in every pair of the second trial. The same score/ITL release
benchmark from the preceding migration was rerun: all 24 workload medians
remain faster than Serde; imported ghost decimal reads are now 23–26% faster
than Serde.

### End-to-end cache persistence

A separate harness compiles the actual preceding and current `load_entries`
and `write_cache_file` bodies (including map building, validation, plot
trimming, directory creation, temporary file writes and replacement). It uses
the same input for both and interleaves writes to the same disposable target,
never the actual runtime cache. The write measurement includes cloning the
payload as the caller does for its snapshot, and checks emitted bytes. Old/old
control: -0.8% load, +2.7% write.

| Actual operation | Serde median | Native median | Paired median improvement |
| --- | ---: | ---: | ---: |
| Load full cache | 108.67 ms | 97.96 ms | 9.7% (9/9 pairs) |
| Write full cache | 139.56 ms | 123.90 ms | 15.0% (8/9 pairs) |

The simpler read/decode and serialize/write benchmarks also improved on both
trials; direct disk-write timing was noisier, so the actual atomic operation
above is the primary I/O comparison. Coin bookkeeping's filesystem procedure
is unchanged; its reported performance is codec-only. No CPU or throughput
claim is made for unmeasured platforms.

Raw samples, source snapshots and the A/B harness are under
`target/json-shell-ab` (`baseline.csv`, `candidate.csv`, `ratio.csv`,
`reciprocal.csv`, `reserve.csv`, `final.csv`, `disk-baseline.csv`,
`disk-candidate.csv`, `score-regression.csv`). The actual cache remains in its
original location. The final release harness is `disk-candidate.exe`, with
`7` for the codec trial and `9 disk` for actual persistence.

## Behavior and verification

- 26 native codec tests and 13 focused runtime tests (the actual shell source
  modules compiled against the existing built application dependencies).
- 22 isolated Serde-reference tests (value parity, typed parity, score and
  shell schemas), including every representative prefix, duplicate aliases,
  defaults, old positional forms, invalid paths, signed zero and 200,000
  independently varied long decimal tokens checked bit for bit.
- Strict native codec Clippy, architecture-boundary checks and the full
  workspace compile. Native codec cross-compiles for
  i686/aarch64 Windows, x86-64/aarch64 Linux, Apple Silicon and x86-64 FreeBSD.
- `cargo tree` for `deadlib-serialize` reports the crate alone, including dev
  and build edges; the pinned reference crate stays isolated.

```powershell
cargo test --locked --offline -p deadlib-serialize --lib --tests
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --features score-schemas --test shell_persistence --test parity --test typed --test score_persistence
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
```
