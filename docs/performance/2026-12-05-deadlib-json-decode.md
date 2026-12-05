# Native typed JSON decoding and device configuration migration

The second JSON stage adds statically dispatched `Decode`, `Reader`,
`ObjectReader` and `ArrayReader`. Typed values are constructed directly
from input, without a temporary JSON value tree. The reader shares the
existing lexical parser and string scanner, borrows unescaped field names
from the input, allocates error storage only on failure, and initializes
fixed arrays in stack storage. A guard drops the initialized prefix if an
element fails. Floating-point tokens are rounded at the requested precision.

The two device schemas use the `json_decode_default!` macro, which retains
the previous Serde defaults, field order for positional array input, strict
unknown-field rejection, duplicate-field checks and enum spellings. The
TeeJUSB writer retains omitted empty ambiguous-serial lists, null optional
fields, and the existing pretty output. Both device crates have removed their
direct Serde and serde_json dependencies. File I/O, validation, default
handling for missing files, and atomic replacement are unchanged.

The native crate has no normal, build, or development dependencies. Other
application Serde users are intentionally unchanged.

## Release A/B

Baseline: `66e4d03946faa6258d5f49c0fbe6ad12ef9bf0a3`, Serde 1.0.229 and
serde_json 1.0.154 with `float_roundtrip`. Rust 1.100.0, Windows x86-64
MSVC, optimized fat LTO and the workspace's static CRT configuration,
Intel Xeon E5-2696 v4, thread pinned to logical CPU 8. The harness compiles
the exact pre-migration config sources and the actual new config sources
into one executable, warms each operation, alternates pair order, and
observes outputs with `black_box`. Compact and pretty bytes are checked
before timing. Inputs use the actual schemas and 0, 1, 4, or 16 devices,
including calibration arrays, booleans, escaped serials, nested sensor
groups, threshold vectors and all three TeeJUSB protocol modes.

The pre-change old-vs-old, three-pair control had median changes from
-7.7% to +5.7%. The table reports the median of nine paired elapsed-time
ratios (negative is faster). Parsing includes typed value construction,
allocation and destruction. File load measures the real `Config::load`
methods on the same warm-cache files, including validation.

| Devices | RE:Flex compact decode | RE:Flex pretty decode | RE:Flex file load | TeeJUSB compact decode | TeeJUSB pretty decode | TeeJUSB file load | TeeJUSB pretty write |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | -18.0% | -17.2% | +0.7% | -28.2% | -8.1% | +0.5% | -20.3% |
| 1 | -21.4% | -18.8% | -0.1% | -19.0% | -7.3% | +1.6% | -31.7% |
| 4 | -21.6% | -17.7% | -1.8% | -19.2% | -10.0% | +1.4% | -41.2% |
| 16 | -21.1% | -17.5% | -5.1% | -18.5% | -10.1% | -1.2% | -41.2% |
| Aggregate | -21.0% | -18.1% | -1.8% | -18.7% | -10.8% | +0.1% | -40.0% |

All 16 typed decode workloads improved in both final trials. The aggregate
is the sum of one operation per device count in each pair. RE:Flex load
improved approximately 1.8% in both trials; aggregate TeeJUSB load was
-1.0% and +0.1%, respectively. Actual file I/O dominates these small config
loads, so the smaller configurations do not show a reliable end-to-end gain.

The real TeeJUSB atomic save produces byte-identical files. A batched
save measurement was dominated by variable sync latency, so the final
test interleaves individual calls in both candidate and old-vs-old
control measurements (40 of each per pair). Median paired save ratios
for 0, 1, 4, and 16 devices were +1.2%, +0.0%, -0.8%, and +1.2%,
respectively, compared with -1.1%, -0.2%, -0.1%, and +1.1% in
the control. Aggregate save ratios were +1.3% and +0.3%. The full
durable-save path remains within observed filesystem variation; no
end-to-end save speedup is claimed. The JSON pretty writer is consistently
faster, and the sync, write and atomic replacement implementation is
unchanged.

Raw samples and the exact baseline source copies are retained locally
under `target/json-typed-ab` (`baseline.csv`, `candidate.csv`,
`final-candidate.csv`, `interleaved-candidate.csv`, and
`src/old_*`). These measurements are for the tested CPU and OS, not a
universal hardware speedup claim.

## Validation

The isolated reference suite keeps Serde and its test vectors outside the
application dependency graph. Typed comparisons cover defaulted structs,
map/sequence forms, unknown and repeated keys, single-byte mutations,
all primitive types used
by the migrated schemas, fixed and variable arrays, exact error messages
and positions, Unicode/escape handling, and 50,000 generated f32 bit
patterns. The device schema comparisons compile the real new config
sources and their unit tests; every prefix of representative persisted
configuration files is compared against the old schema.

```powershell
cargo test --locked --offline -p deadlib-serialize -p deadsync-reflex -p deadsync-input-fsr --lib --tests
cargo test --locked --offline --manifest-path tools/json-reference/Cargo.toml --features device-schemas --target-dir target/json-typed-ab/reference-build --test typed --test device_schemas --test parity
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
```
