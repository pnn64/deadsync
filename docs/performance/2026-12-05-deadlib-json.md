# Dependency-free JSON value codec and typed writer

The first JSON migration adds `deadlib_serialize::json`, with an owned value
reader, compact and pretty writers, and a statically dispatched `Encode`
trait for writing typed structures without building a temporary value tree.
It preserves sorted keys and last-key-wins behavior for dynamic JSON objects,
integer versus floating-point representation, negative zero, strict UTF-8
and Unicode escapes, the previous nesting limit, and the reference number
spelling. The JSON number parser uses an exact short-decimal fast path and
the standard decimal parser for longer tokens. The string scanner uses a
single SSE2 mask on x86-64 and a portable word scan elsewhere. Finite float
writing uses the locally maintained MIT-licensed Schubfach formatter adapted
from `zmij` 1.0.23, matching the pinned reference. The native crate has no
normal, build, or development dependencies.

The Lua `JsonDecode` and `JsonEncode` host functions now use native values.
Their existing sparse-array rules, error fallback, conversions, and table
iteration remain unchanged. RE:Flex configuration saving writes its typed
schema directly with compile-time field prefixes, preserving field order and
the exact pretty-printed file format. Its typed deserialization remains on
Serde at this stage (see [typed reader migration](2026-12-05-deadlib-json-decode.md)
for the subsequent change). Other Serde-derived types and JSON callers remain on the reference
implementation until separately validated; this is not a claim of whole-app
Serde removal or a drop-in implementation of the Serde derive framework.

## Release comparison

Baseline: `11a17f5ce17feb423c8e48e40c1ac38bd5270e2e`, `serde_json` 1.0.154
with `float_roundtrip`. Both variants used Rust 1.100.0, Windows x86-64
MSVC, optimized fat LTO builds and the workspace static CRT configuration
on the Intel Xeon E5-2696 v4. The harness pinned the primary thread to
logical CPU 8, warmed each workload, and alternated pair order. The changes
below are median paired elapsed-time ratios, including output allocation
and destruction. All compared inputs and output bytes were equivalent.

### Owned value workloads

The reference tool deterministically samples the checked-in game fixtures
by size. The old-vs-old baseline control had median variation between
-2.91% and +3.72%. The selected value codec measurements use nine pairs.

| Input group | Files | Total bytes | Parse | Compact write | Pretty write | Parse + write |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| <2 KiB | 48 | 46,198 | -20.41% | -16.81% | -17.54% | -15.70% |
| 2–64 KiB | 40 | 401,344 | -15.38% | -11.36% | -20.75% | -13.50% |
| 64 KiB–1 MiB | 16 | 3,885,047 | -12.30% | -10.90% | -22.53% | -13.88% |
| >=1 MiB | 3 | 9,158,701 | -16.01% | -2.96% | -11.60% | -14.54% |

All 16 groups improved in median time; all nine parse and round-trip pairs
improved for each size group. These timings include construction and
destruction of the entire dynamic tree, not only lexical scanning.

### Actual Lua host functions

The independent harness builds the exact previous compatibility host and
the native host, with the same helper functions and native Lua VM. It
prepares fresh VMs, warms the calls, compares the resulting round-trip JSON,
and times the actual VM host calls, including conversion to/from Lua tables
and Lua string interning. Eleven paired samples:

| Input | Decode | Encode | Faster pairs, decode/encode |
| --- | ---: | ---: | ---: |
| Small synthetic object | -3.55% | -2.45% | 8/11, 9/11 |
| `actor-class-call-provenance.json` | -1.86% | -1.98% | 7/11, 8/11 |
| `actor-class-inventory.json` | -6.31% | -1.59% | 11/11, 10/11 |
| `actor-lookup-provenance.json` | -9.24% | -2.04% | 11/11, 9/11 |

### Typed RE:Flex configuration writing

Both sides use the actual configuration schema, with the selected number of
devices, sensor arrays, calibration and serial strings. The benchmark
compares compact and pretty output before timing and checks bytes after
both real atomic-save functions. It also verifies that the existing loader
accepts the native output. The first generic writer was slower on compact
device arrays; batching `u16` and boolean tokens and precomputing static
field prefixes removed that regression. Eleven paired samples:

| Devices | Compact writing | Pretty writing | Full atomic save |
| ---: | ---: | ---: | ---: |
| 0 | -22.62% | -10.01% | -2.72% |
| 1 | -32.02% | -28.74% | +1.52% |
| 4 | -37.78% | -31.51% | -0.30% |
| 16 | -41.90% | -33.69% | -1.57% |
| Aggregate | -39.91% | -33.62% | -0.89% |

The aggregate is the sum of one operation per size in each paired sample.
All 11 compact and 11 aggregate pretty pairs improved. Full save times
include directory handling, filesystem writes and atomic replacement; the
small variations are dominated by filesystem noise. The aggregate save
improved in eight of eleven pairs, while the one-device series varied
around parity. The migrated JSON writing itself is consistently faster.

## Compatibility and reproduction

- The isolated `tools/json-reference` Cargo workspace retains a pinned
  reference implementation and applicable upstream test vectors. It is
  excluded from the application workspace and never adds dependencies to
  the native crate.
- The differential suite matched 2,562 retained JSON fixtures, including
  exact value trees, number types and binary float bits, text output, and
  rejection diagnostics. The tests also cover every prefix of representative
  documents, generated decimal tokens, 100,000 random f64 and 100,000 random
  f32 bit patterns, every u16 value, boolean arrays and Unicode escapes.
- The 17 native codec/XML tests, 17 RE:Flex tests, and four focused Lua
  integration tests passed. The locked workspace, architecture and Clippy checks passed;
  the native crate compiled for i686 and ARM64 Windows, x86-64 and ARM64
  Linux, ARM64 macOS and x86-64 FreeBSD.

Reference and raw measurement commands (run from repository root):

```powershell
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-ab/build --test parity -- --test-threads=1 --nocapture
cargo run --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --target-dir target/json-ab/build -- 9
cargo test --locked --offline -p deadlib-serialize -p deadsync-reflex --lib --tests
cargo test --locked --offline -p deadsync-song-lua --features test-support --test compat_globals --test unit_host --test integer_width json -- --test-threads=1
```

The local whole-host and typed-config comparison sources and baseline
snapshots are in `target/json-ab/lua` and `target/json-ab/reflex`; their raw
selected timing records are `lua-final.csv` and `reflex-v3.csv`. The owned
codec records are `native-final.csv`. The recorded benchmark builds use the
workspace static CRT; none of these reference dependencies ships with the
native crate.
