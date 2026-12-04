# Native release version parsing and ordering

`deadsync-version` parses and orders release versions directly. The build version is parsed at compile time. Windows version labels read the live environment through the wide-character API using a stack buffer, and valid overrides supply their validated text directly to the label formatter. The updater deserializes assets into their final type and collects eligible releases as it reads the feed.

## Release comparison

The baseline was `d8555c373` with `semver` 1.0.28. Both sides used Rust 1.100.0 on Windows x86-64, release optimization, fat LTO, and the workspace's static CRT configuration. The harness pinned one logical CPU on an Intel Xeon E5-2696 v4. It checked output equality before timing, warmed up each implementation, and alternated run order across 11 paired samples. The percentages use the median paired change in elapsed time.

The inputs include the updater's saved GitHub release fixtures, ordinary release tags, full-width numeric components, prereleases, build metadata, and malformed tags. Updater timings include decoding the full in-memory response, constructing the result, and dropping it. The comparison covers local version and updater work.

| Workload | Median reduction | Faster pairs |
| --- | ---: | ---: |
| Current version, tag, and User-Agent with no override | 36.1–44.6% | 11/11 each |
| Current version, tag, and User-Agent with a prerelease and build override | 58.4–70.0% | 11/11 each |
| Stable and extended tag parsing | 43.8%, 29.6% | 11/11 each |
| Invalid tag rejection | 28.6% | 11/11 |
| Stable and extended version ordering | 27.3%, 8.0% | 11/11, 10/11 |
| Equality of separate stable and extended copies | 17.8%, 25.4% | 11/11 each |
| Stable and extended version display | 34.7%, 44.1% | 11/11 each |
| Complete single release and release feed parsing | 1.1%, 3.7% | 8/11, 11/11 |
| Release feed parsing and rollback selection | 5.5% | 11/11 |

The combined single-release parse and classification run took 2.3% less time in the final series, with 10 faster pairs. An earlier series measured 0.8% more time for that combined workload.

The local measurement bundle is in `target/deadsync-version-ab`. The runner builds both updater implementations from the repository. Run the following from the repository root to reproduce the timings on this host.

```powershell
python target/deadsync-version-ab/prepare_updater.py
cargo build --locked --offline --release --features updater --manifest-path target/deadsync-version-ab/Cargo.toml
target/deadsync-version-ab/target/release/version-ab.exe 12
```

## Compatibility

The differential check covers 65,536 generated versions, prerelease and build ordering pairs, padded output, and exact debug text. It also compares full updater results and malformed release-feed diagnostics against the baseline. The override tests cover Unicode whitespace, invalid UTF-16 on Windows, and values on both sides of the Windows buffer boundary. The crate compiled for i686 Windows, AArch64 macOS, and AArch64 Linux.

The version and updater suites passed 198 tests. The updater continues to use total ordering, including build metadata. Cargo's all-target runtime graph for `deadsync` no longer includes `semver`.
