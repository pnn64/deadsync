# Native XML readers

`deadlib-serialize` is a dependency-free home for structured data readers.
It contains the ITGmania profile reader formerly in `deadsync-import` and
the attribute-only legacy actor reader formerly implemented using
`quick-xml` in `deadsync-song-lua`. The profile API remains available as
`deadsync_import::xml`. The readers share predefined entity recognition,
but retain their different compatibility contracts: profile text and
permissive legacy profile parsing versus borrowed actor attributes, strict
attribute entity handling, matching closing tags, and the actor depth limit.
The actor reader borrows names and unchanged values from the source document
rather than allocating a separate string for each. The profile reader uses
byte-oriented name and whitespace scans and a direct-text leaf fast path.
The direct `quick-xml` 0.42.0 dependency is gone; 0.41.0 remains transitive
through `wayland-scanner` and `xcb` on other platforms.

## Release comparison

Baseline: `eef234b467fbb90c99c6aaef92548b90b3907116`, original profile
reader and `quick-xml` 0.42.0. Both variants used Rust 1.100.0, Windows
x86-64 MSVC, fat LTO, release optimization and the workspace static CRT
configuration on an Intel Xeon E5-2696 v4. The harness contains the exact
baseline reader and materializer source snapshots and the native crate,
pins its calling thread to logical CPU 8, warms the workloads, and alternates
baseline/candidate order. Changes are median paired elapsed-time ratios.

### Legacy chart XML

Inputs come from the retained Eros and Apollo fixture and installed song
XML files. Deduplication by complete input contents yielded 331 distinct
UTF-8 documents: 304 accepted and 27 rejected by the original reader. Both
implementations produced identical trees or diagnostics for every document,
and identical Lua source or materialization error for every path selected
from that corpus. Full materialization timings include file reads, resource
resolution, and Lua source generation for the 147 documents that both
could materialize successfully. Results are from nine paired samples.

| XML size | Parsed documents | Materialized documents | Parse time change | Materialize time change |
| --- | ---: | ---: | ---: | ---: |
| < 2 KiB | 161 | 82 | -55.18% | -2.79% |
| 2–16 KiB | 105 | 49 | -50.90% | -0.88% |
| >= 16 KiB | 38 | 16 | -56.98% | -1.34% |
| Aggregate | 304 | 147 | -55.70% | -1.30% |

All nine pairs improved for each parsing group. Eight of nine pairs
improved for the aggregate file-to-Lua path. These measurements cover the
changed reader and materializer, not unrelated Lua VM or gameplay costs.

### ITGmania profile XML

The baseline `SAMPLE_STATS` fixture was scaled by repeating the song
element within one valid `Stats` root, with a distinct song directory per
element. Each file was tested directly and as gzip. The harness compared
entire parsed trees and the complete `read_profile_dir` output. The full
read measurements include filesystem metadata, reading, decompression where
applicable, parsing and score extraction. Results combine two nine-pair
series of the selected leaf-fast-path implementation.

| Songs | Uncompressed bytes | Parse time change | Plain profile read | Gzip profile read |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 1,627 | -2.13% | -0.35% | -0.65% |
| 16 | 24,688 | -1.02% | -0.50% | -0.74% |
| 256 | 393,964 | -0.94% | -1.34% | -2.05% |
| 2,048 | 3,152,900 | -2.50% | -1.84% | -1.61% |
| Aggregate | | -2.37% | -1.69% | -1.70% |

The aggregate uses the sum of the per-file elapsed times in each paired
sample. The parse aggregate improved in 15/18 pairs, plain reads in 14/18,
and gzip reads in 13/18. Small profile read differences are near the
filesystem timing noise floor. Neither profile workload nor the legacy
actor workload established a regression.

## Verification

- 11 native XML tests and 56 profile-import tests passed, including
  import pipeline and allocation controls.
- The two active legacy actor integration tests passed, including the
  compiled Lua and command-value behavior test. The long, ignored Eros and
  Apollo full-playback test was not run.
- The independent A/B harness matched the complete XML corpus and focused
  compatibility cases for malformed tags, references, attributes, prologs,
  CDATA and Unicode whitespace, plus the scaled profile fixtures.
- The locked workspace check, new architecture test, and native crate
  Clippy check passed. Cross-compilation checks passed on i686 and ARM64
  Windows, x86-64 and ARM64 Linux, ARM64 macOS and x86-64 FreeBSD.

The local harness, original source snapshots, input generator and raw timing
logs are under `target/serialize-ab` (`final-v4.csv` and
`profiles-final-repeat.csv` contain the selected comparisons). Run from the
repository root, with the installed songs available:

```powershell
python target/serialize-ab/prepare_profiles.py
cargo build --release --locked --offline --manifest-path target/serialize-ab/Cargo.toml --target-dir target/serialize-ab/build --features native
target/serialize-ab/build/release/serialize-ab.exe 9
target/serialize-ab/build/release/serialize-ab.exe 9 profile
cargo test --locked --offline -p deadlib-serialize -p deadsync-import --lib
cargo test --locked --offline -p deadsync-song-lua --features test-support --test legacy_actors -- --test-threads=1
cargo check --workspace --locked --offline
```
