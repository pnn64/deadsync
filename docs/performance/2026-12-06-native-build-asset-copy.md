# Native build-time asset staging

Baseline `627347a687e140a8a3c3da0b9477bb8fbfefed54`, fs_extra 1.3.0.
The only caller was the root build script's overwrite-enabled directory
copy, with the other options left at their defaults. Replace it with
the dependency-free standard-library helper in
`build_support/copy_assets.rs`. Cargo profile directory resolution,
Windows resource and stack configuration, and build-info behavior
are unchanged.

The previous code enumerated the entire source tree, queried its
metadata repeatedly, accumulated unused byte totals, converted all
paths to strings, rebuilt destination paths, and then checked each
source file for existence and regular-file status before the actual
standard-library copy. The retained helper plans the destinations
during one traversal, uses directory-entry metadata (which Windows
enumeration already supplies for regular entries), follows source
links explicitly and omits size accumulation and redundant
pre-copy probes. It retains the original preflight enumeration,
parent-first directory creation and depth-first file order; every
source file is still copied via std::fs::copy, with the OS's same
copy/overwrite/permission behavior. No content or timestamp-based
skipping, deletion of destination-only files, parallel copy, or
directory permission changes are introduced. Missing source metadata
still means no operation, parent profile directories must exist,
and invalid source names, dangling links and conflicting destination
entries preserve the observed success/failure and partial-output
behavior. Errors now use standard io::Error rather than the removed
crate's error type.

## Performance

Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO,
Intel Xeon E5-2696 v4, local C: volume. The release harness invokes
the actual previous fs_extra call with identical options and the
retained production helper. The real workload is the repository's
complete assets tree: 1,492 files, 120 subdirectories, 165,754,524
bytes. The held synthetic workload has 960 small files across 40
groups with 40 empty subdirectories, exercising metadata-heavy
copies. Each sample times the entire scan/create/copy operation;
fresh targets are already-existing empty profile directories,
overwrite targets already contain a full copy plus a stale file.
These are warm filesystem observations, not forced cold-device or
whole-Cargo-build timings.

Three alternating old/old pairs establish control; two retained
trials of five alternating old/native pairs follow. Preparation,
source creation, snapshot verification and cleanup of owned benchmark
directories are outside timing. In both trials, the first paired
result of each workload is compared byte-for-byte, including
directory names, empty directories, file readonly attributes and
the preserved stale entry.

Second-trial median milliseconds and paired median time reductions
(positive means faster):

| Workload | Previous / native (ms) | Old/old | Native trials 1/2 |
| --- | ---: | ---: | ---: |
| Whole assets, fresh | 2050.3 / 1704.8 | +7.1% | +18.1% / +19.8% |
| Whole assets, overwrite | 1805.4 / 1581.9 | +0.1% | +12.9% / +11.6% |
| Small files, fresh | 1207.3 / 997.7 | -2.5% | +14.8% / +19.7% |
| Small files, overwrite | 1027.8 / 866.0 | +1.0% | +17.5% / +16.0% |

All four workloads improve in both trials beyond their old/old
variation. No existing file is skipped to manufacture the gain.
These improvements apply to asset staging when the build script
actually runs.

Saved release harness and samples: `target/fs-extra-ab`,
including `build-baseline.rs`, `src/main.rs`, `src/bin/parity.rs`,
`control.csv`, `candidate-1.csv`, `retained.csv`, and
`semantic-parity-valid-junction.log`.

## Validation

- Permanent asset-copy tests passed for nested/Unicode/empty files
  and directories, overwrite/truncation, destination-only entries,
  absent and invalid roots, missing target parents, directory/file
  conflicts, and file permissions. The source-symlink test is
  available on Unix and Windows; the Windows runtime skipped the
  symlink-specific assertions because the environment lacked the
  required privilege.
- The independent fs_extra harness matched success/failure and
  output trees for missing source, non-directory source, missing
  target, empty-directory collision, conflicting target file type,
  overwrite, and a valid Windows directory junction; both also
  rejected an invalid junction target and left identical destination states.
- The root manifest and lockfile no longer contain fs_extra.
  The only retained build dependency is the existing Windows
  resource compiler helper, unrelated to asset copying.
- `cargo check --offline --workspace --all-targets` and locked
  offline Cargo metadata succeeded. The dependency boundary test passed.
- The actual build output matched all 1,492 source asset files
  byte-for-byte (165,754,524 bytes) and contained all 120 subdirectories.
- The asset-copy tests compile for x86_64-unknown-linux-gnu and
  aarch64-apple-darwin (metadata-only cross-target checks). Runtime
  tests and performance measurements were conducted on Windows.
