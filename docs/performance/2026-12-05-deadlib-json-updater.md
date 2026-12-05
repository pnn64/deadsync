# Native updater JSON schemas

The updater now decodes GitHub release objects and feeds, its persisted
cache, and the recovery journal directly with `deadlib-serialize`.
The existing data types remain available at their previous public module
paths. Release classification and list filtering, cache legacy defaults,
journal version/state representation, unknown-field handling, duplicate
known-field rejection, and diagnostic context are retained. Only the
JSON codecs changed; download, verification, path validation, file
replacement, recovery, and atomic-write logic are unchanged.

The updater has removed its direct Serde and serde_json dependencies and
the unused ureq JSON feature. The native JSON crate is still dependency-free.

The journal requires a fallible writer because a native OS path may not
be representable as UTF-8. The new fallible object/array/field writer
rolls back partial output on error. Path conversion preserves the original
error message and an invalid path never reaches the file-writing phase.
The native path reader decodes common escaped Windows paths into
uninitialized 1 KiB stack storage, performs a single owned-string
allocation, and continues larger paths on the heap without rereading
the decoded prefix. General Unicode/control escapes still use the full
string decoder.

## Release comparison

Baseline: `15b2d13cbfaad510159c9f9de8445414affca802`, Serde 1.0.229,
serde_json 1.0.154 with `float_roundtrip`. Rust 1.100.0, Windows x86-64
MSVC, optimized fat LTO, static CRT, Intel Xeon E5-2696 v4, logical CPU 8.
The exact previous wire schemas and public release parsing functions
were preserved before changes. A five-pair old-vs-old control showed
median changes ranging from -9.4% to +6.6%.

The paired release harness compiles those schemas and the actual native
`wire.rs`, warms both paths, alternates pair order, and verifies equivalent
release results and cache/journal bytes. Measurements include construction,
allocation and destruction. The final nine-pair medians:

| Release input | Decode and conversion |
| --- | ---: |
| Checked-in latest-release fixture | -24.1% |
| Checked-in release-list fixture | -17.8% |
| 30-release feed constructed from the latest fixture | -22.7% |

| Cached assets | Pretty decode | Pretty encode |
| ---: | ---: | ---: |
| 0 | -24.9% | -10.5% |
| 1 | -20.9% | -43.9% |
| 5 | -16.7% | -50.4% |
| 30 | -19.1% | -53.1% |

| Journal operations / path distribution | Pretty decode | Pretty encode |
| --- | ---: | ---: |
| 0 | -52.1% | -33.6% |
| 1 | -38.2% | -26.9% |
| 16 | -22.5% | -28.2% |
| 256 | -19.1% | -31.8% |
| 1024 | -16.9% | -28.4% |
| 16, ordinary Windows paths | -23.9% | -27.4% |
| 256, ordinary Windows paths | -21.7% | -33.5% |
| 16, long Windows paths | -27.9% | -39.4% |
| 256, long Windows paths | -20.8% | -38.6% |
| 16, Unix-style paths | -21.2% | -55.9% |
| 256, Unix-style paths | -13.3% | -63.9% |
| 16, very long Windows paths (~2 KiB each) | -32.8% | -36.4% |
| 256, very long Windows paths (~2 KiB each) | -20.6% | -26.6% |

All 37 final codec workloads improved in median time. The original generic
path decoder regressed large journals by 36–51%, so it was not retained.
The specialized stack path and heap continuation removed that regression,
including paths substantially longer than the stack capacity.

### Actual file operations

The second harness also compiles the exact cache save/load and journal
load/atomic-write method bodies on both sides, using identical files
inside the benchmark's own scratch directory. Each operation is
individually interleaved, with an old-vs-old control. Output bytes are
checked after both save paths. File operations retain the original
filesystem and sync behavior; small files are dominated by OS I/O.

| Workload | Input size | Paired load change, trials 1 / 2 | Paired save change, trials 1 / 2 |
| --- | ---: | ---: | ---: |
| Cache | 0 assets | -0.6% / -0.5% | -0.1% / +13.1% |
| Cache | 5 assets | -1.7% / -1.0% | +6.4% / -0.6% |
| Cache | 30 assets | -4.1% / -4.1% | -0.8% / -2.2% |
| Journal | 1 op | -1.8% / -0.6% | +0.4% / +14.4% |
| Journal | 16 ops | -3.4% / -2.7% | -0.6% / +2.0% |
| Journal | 256 ops | -14.0% / -13.2% | -2.9% / -3.0% |
| Journal | 1024 ops | -17.5% / -16.9% | -4.4% / -5.3% |

All file-load medians improved in both trials, with repeatable gains for
large journals and caches. Large journal saves also improved in both.
Small-file save timings have substantial filesystem variation
(old-vs-old save control medians ranged from -14.3% to +10.7% across
both trials). The new serializer emits identical bytes in a fraction
of the CPU time and performs the same filesystem calls, but no
small-file save speedup is claimed.

The exact baseline schema, input generation, measurement code and raw
samples are retained locally under `target/json-updater-ab`, including
`baseline.csv`, `candidate.csv`, `heap-path.csv`, `io.csv` and
`io-final.csv`.

## Validation

The isolated reference suite compares the actual native wire module
with the original Serde schemas, checked-in release fixtures, legacy
cache defaults, positional forms, malformed inputs, every prefix of
representative payloads, and the exact error text for unrepresentable
native paths. The updater's recovery tests also verify that a failed
serialization leaves the existing journal unchanged. The previous JSON
value, typed device, and FFprobe tests remain in the reference suite.

```powershell
cargo test --locked --offline -p deadlib-serialize -p deadsync-updater -p deadlib-video -p deadsync-reflex -p deadsync-input-fsr --lib --tests
cargo test --locked --offline --manifest-path tools/json-reference/Cargo.toml --features device-schemas,updater-schemas --target-dir target/json-typed-ab/reference-build --test typed --test device_schemas --test probe --test release_cache_journal --test parity
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
```
