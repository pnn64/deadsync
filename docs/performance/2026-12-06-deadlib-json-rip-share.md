# Native Rip Packs sharing JSON

Rip report construction and ID replies now use the dependency-free
`deadlib-serialize` crate. The report writer emits the same compact bytes in
the same order, projecting the eligible eras, author/avoid names and cards
straight into the output instead of allocating intermediate vectors. Its output
capacity hint is bounded by the existing 30-song and 60-key limits; it still
counts the exact complete JSON bytes against the 64 KiB limit. Folder
validation checks the prohibited ASCII bytes directly (none can occur inside
a UTF-8 multibyte character), and short names/credits can skip counting
characters when their byte lengths already fit. UTF-16 truncation, code-point
limits, clamping, omitted empty thrown lists and exact error messages remain
unchanged. The typed answer reader borrows unescaped ID text and copies it
only after validating the 16 lowercase hexadecimal digits; escaped text
uses the decoder-owned buffer.
Request transport, timeouts, KEEP handling and sharing opt-in are unchanged.

## Release measurement

Baseline `24ae94181122fa3b381a3222bf7cbb148276a357`: the preceding production
report builder and Serde reply definition, using Serde 1.0.229 and serde_json
1.0.154 with float_roundtrip. Rust 1.100.0, Windows x86-64 MSVC, static CRT,
release fat LTO, Intel Xeon E5-2696 v4, logical CPU 8. Benchmark input uses
representative song names, card fields and limits from the existing
report schema, with repeated ASCII, quoted Unicode and supplementary-plane
characters for the large cases. Both implementations use the same fixed
UTC date (2026-12-06) to isolate the report conversion; the production date
lookup itself is unchanged.

The test includes report validation, clipping, integer and string conversion,
allocation, complete output/error construction and destruction. The reply
test includes recognition, parse, validation and returning the owned ID.
All cases compare return values exactly before timing. No live requests
are made and remote service latency is outside the measurement boundary.

Nine alternating old/old pairs establish the control. Two independent trials
of nine alternating old/native pairs follow. The table reports median
nanoseconds per operation (trial 2), plus the median paired time reduction
in each trial.

| Workload | Serde / native median (ns) | Trial 1 reduction | Trial 2 reduction |
| --- | ---: | ---: | ---: |
| No reportable songs or thrown keys | 77.27 / 74.06 | 6.2% | 0.9% |
| Re-rip with only 60 thrown keys | 1501.43 / 1032.21 | 32.3% | 31.7% |
| One song | 1157.48 / 465.78 | 60.7% | 60.8% |
| Two songs | 1649.79 / 690.71 | 60.5% | 58.1% |
| 30 songs | 11904.03 / 6145.27 | 49.8% | 49.5% |
| 60 songs, half filtered | 13272.51 / 7161.70 | 47.3% | 45.4% |
| 10 Unicode/escaped songs | 49530.30 / 36469.28 | 23.9% | 19.1% |
| Oversize Unicode report | 122805.55 / 98703.50 | 14.9% | 19.6% |
| Valid ID | 139.91 / 119.47 | 11.7% | 13.7% |
| Valid ID and unknown fields | 305.80 / 200.92 | 31.2% | 32.3% |
| Invalid hexadecimal ID | 146.98 / 53.88 | 59.1% | 62.8% |
| Escaped ID | 327.64 / 149.51 | 52.0% | 55.7% |
| Duplicate ID field | 629.92 / 367.80 | 39.1% | 41.6% |

The old/old paired-median variation is between -4.1% and +5.0%. The empty
report rejection is effectively unchanged (no JSON is produced), while
every actual report and all five reply workloads improved in every pair
of trial 2. Trial 1 included individual outliers for the 30-song and
oversize reports, so the second trial was required to confirm those gains.
No claim is made about network-bound end-to-end latency or other CPU families.

The preserved source snapshots, standalone benchmark harness, executable and
raw results are in `target/json-rip-share-ab` (`control.csv`,
`candidate-1.csv`, `candidate-2.csv`, `native.exe`). Reproduce on the same
machine with:

```powershell
cargo build --release --offline --manifest-path target/json-rip-share-ab/Cargo.toml --target-dir target/json-rip-share-ab/build
& target/json-rip-share-ab/build/release/rip-share-ab.exe
cargo build --release --offline --manifest-path target/json-rip-share-ab/Cargo.toml --target-dir target/json-rip-share-ab/build --features native
& target/json-rip-share-ab/build/release/rip-share-ab.exe
```

## Validation

- Four isolated release reference tests using the actual production wire
  module and the original Serde definitions: exact bytes and errors,
  64 KiB acceptance/rejection, numeric limits, ordering, filtered folders,
  clipped names, Unicode and ASCII filename validation, positional replies,
  missing/duplicate fields, malformed input prefixes and byte mutations,
  and deep ignored data.
- Full locked offline workspace check and compilation of all
  deadsync-online tests passed. The existing sharing integration tests
  were not run as a full online test binary in this pass.
- Production Rip Packs sources have no remaining Serde JSON conversions;
  existing tests retain their Serde checks. Other online subsystems are
  unaffected.

```powershell
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --test rip_share
cargo check --workspace --locked --offline
cargo check --locked --offline -p deadsync-online --tests
```
