# Native performance-case manifest and result artifact

The shell's final production JSON formats now use `deadlib-serialize`.
`--perf-case` still accepts precisely the existing strict manifest schema,
including missing optional audio fields, object and positional forms, path
handling and error diagnostics. The runtime still validates the same hashes,
resolves the same paths, enforces the same configuration and launches the
same gameplay path. The result writer retains every field, order, flattened
phase-tail counter, integer and float representation, and two-space indentation.
All result fields are infallible native JSON values; the old fallible encoding
branch is no longer necessary. File-write error handling is unchanged.

The frame-pacing collection and aggregation code is unchanged. Wire schemas
live separately from the capture logic, and encode using statically named
fields rather than a generic Serde serializer. `deadsync-shell` now has
`serde` and `serde_json` only as dev dependencies for existing regression
fixtures. Other application crates still use Serde; the native JSON crate
remains dependency-free.

## Release comparison

Baseline: `e40cfe9edce6d835927680be66327cfa355b0944`, the exact preceding
Serde-derived schema definitions, Serde 1.0.229, serde_json 1.0.154 with
`float_roundtrip`. Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO,
Intel Xeon E5-2696 v4, logical CPU 8. Old/old control used five alternating
pairs; old/native used nine pairs, with allocation and destruction included.
Report percentages are median paired elapsed-time differences. Controls for
in-memory cases ranged from -4.7% to +4.6%.

Inputs are actual manifests and result artifacts retained from the collection
A/B performance cases under `target/collection-ab`: Lua baked, Lua runtime,
wgpu 240 FPS and wgpu uncapped. The manifests are about 2 KiB, the result
artifacts about 10 KiB. The result harness reconstructs the actual preceding
and current typed structs outside the timed region; the preceding writer
reproduces the captured result bytes exactly, then both writers are checked
for byte equality in compact and pretty modes.

| Case | Manifest decode | Result pretty encode | Result compact encode |
| --- | ---: | ---: | ---: |
| Lua baked | -11.2% | -35.3% | -45.9% |
| Lua runtime | -17.2% | -41.5% | -46.3% |
| wgpu 240 FPS | -14.2% | -38.1% | -46.3% |
| wgpu uncapped | -14.1% | -38.3% | -45.7% |

All twelve in-memory workloads improved beyond the observed control range.
Both result formats improved in all nine pairs for all four captures. The
native pretty output is the actual application path; compact output is an
additional check. No gameplay frame-rate gain is claimed because JSON is
used only before and after the opt-in measured frames.

### Actual I/O and case loading

Reading the actual wgpu manifest file and decoding it was 2.6% faster
(paired old/old control -0.9%). Pretty serialization followed by writing the
same disposable path was at filesystem-limited parity (paired -0.4%, control
-3.1%). Writes dominated the latter elapsed time; no file-write speedup is
claimed. The same exact bytes reach `std::fs::write` for both implementations.

A separate fat-LTO harness compiles the complete preceding and current
`LiveCase::from_args`/`load` modules against the same release application
configuration/profile/hash dependencies. Both resolve and validate the real
case manifests, config files and simfiles and produce identical `LiveCase`
values. No live case assets are written. Each pair includes 100 full loads.
The second trial has these medians:

| Complete loader | Old/old control | Trial 1 change | Trial 2 change | Trial 2 Serde / native median |
| --- | ---: | ---: | ---: | ---: |
| Lua baked (9.5 KiB chart) | -1.1% | +0.3% | -1.3% | 841.6 / 826.3 ?s |
| wgpu 240 (85 KiB chart) | +1.0% | +0.6% | -1.5% | 1308.4 / 1290.9 ?s |

Small variations are consistent with file I/O and hashing dominating the
load. There is no demonstrated end-to-end regression. The second run was
slightly faster for both cases; the first was within the old/old control.

Raw source snapshots, harness, binaries and samples are retained in
`target/json-perfcase-ab` (`baseline.csv`, `candidate.csv`, `load-baseline.csv`,
`load-candidate.csv`, `load-final.csv`). The standalone loader can be run with
`control` for old/old and no argument for old/native. Actual inputs remain in
their original locations.

## Validation

- The isolated reference suite compiles the actual native manifest, pacing
  report and artifact schemas. It checks every manifest prefix, exact strict
  diagnostics, duplicate/unknown/missing fields, optional audio fields,
  positional forms, and exact compact and pretty bytes including flattened
  counters. Its checked-in fixtures are sanitized copies of real case shapes.
- All four existing `LiveCase` runtime tests passed, compiled from the actual
  source against built application dependencies. The release full-loader
  harness also checked identical validated case values.
- Full locked offline workspace compilation and the three relevant
  architecture-boundary checks passed. The shell has no direct normal Serde
  dependency; test fixtures retain it. The complete shell test suite was not
  rebuilt for this wire-only change.

```powershell
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --test perf_case
cargo check --workspace --locked --offline
cargo tree --locked --offline -p deadsync-shell --edges normal --depth 1
cargo tree --locked --offline -p deadlib-serialize --edges normal,build,dev
```
