# Native Lua live-broadcast JSON snapshots

The live source-broadcast observer now returns native
`OrderedValue<'static>` parameters instead of building Serde JSON trees.
The native stack encoder is separate from the callback/clock/message
dispatch code. Omitted parameters, explicit nil, listener snapshots,
array/table selection, string/path normalization, function metadata,
integer ranges, nonfinite and unsupported values, depth/entry limits,
cycle and stringified-key collision errors retain the preceding behavior.
The array and object traversal order and exact JSON bytes are preserved.

Dense one-based Lua array keys no longer allocate decimal strings.
The encoder tracks numeric indices while walking the table, then emits
in traversal order if already ascending or retains the existing indexed
scatter for another dense order. Sparse/mixed keys are formatted only
when their object representation is required. Objects use a dense vector;
small tables detect colliding names without a hash allocation and wider
tables index borrowed names, without cloning key text. Collision errors
are still deferred until all child values have been encoded. Primitive
values use the native number and string representations directly.
Function metadata shares static keys and labels. No dependency is added
to the production serializer or Lua observer. The remaining Lua trace
and test-only observation Serde paths are outside this stage.

## Release comparison

Baseline `1a69e3f2dfb7cdac040b6a74e2b43d28fea51b24`, the actual preceding stack-to-Serde
encoder extracted verbatim from `actors/live_sources.rs`. Both variants
use the same dependency-free DeadLib Lua VM and host calls, compile-time
identical fixtures, and the actual native production encoder. Serde JSON
1.0.154 with `float_roundtrip,preserve_order` and indexmap 2.14.2;
Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO, Intel Xeon
E5-2696 v4, pinned to logical CPU 8.

Each operation calls an actual native host function from the VM with a
rooted Lua value, traverses its NativeStack (including table and function
metadata access), constructs the JSON value/error, consumes and destroys
the result, and restores the stack. Lua fixture creation and the unchanged
outer broadcast/clock/listener machinery are outside the timed boundary.
Exact serialized bytes/errors are compared before measurement; formatting
is not included in the capture timing. Nine alternating-order pairs for
each workload, in two retained trials. Old/old control variation ranged
from -2.5% to +2.1%.

Per-operation median nanoseconds in the confirmation trial, with paired
median elapsed-time reductions (positive means faster):

| Workload | Previous / native median (ns) | Trial 1 reduction | Trial 2 reduction | Wins (trial 2) |
| --- | ---: | ---: | ---: | ---: |
| nil | 180.40 / 182.51 | +4.4% | -0.8% | 4/9 |
| bool | 182.63 / 186.47 | -1.1% | -2.3% | 2/9 |
| integer | 189.64 / 190.79 | -1.7% | -0.8% | 4/9 |
| fraction | 196.88 / 190.69 | +4.5% | +1.8% | 7/9 |
| string | 306.15 / 311.10 | -0.2% | -1.4% | 4/9 |
| empty-table | 657.76 / 676.52 | +1.6% | -2.0% | 3/9 |
| array-5 | 2669.87 / 1727.06 | +34.9% | +35.2% | 9/9 |
| array-64 | 23720.73 / 10776.19 | +51.8% | +54.6% | 9/9 |
| array-256 | 93749.94 / 40143.78 | +55.0% | +57.8% | 9/9 |
| sparse | 2876.52 / 2051.49 | +27.0% | +29.3% | 9/9 |
| mixed | 3103.82 / 2258.36 | +25.9% | +26.6% | 9/9 |
| object-16 | 7141.44 / 5506.63 | +22.7% | +24.4% | 9/9 |
| object-128 | 48105.77 / 37426.86 | +23.5% | +22.8% | 9/9 |
| nested | 9949.83 / 7319.99 | +27.9% | +26.2% | 9/9 |
| function | 1532.91 / 701.86 | +54.6% | +53.9% | 9/9 |
| collision | 1664.66 / 1297.35 | +23.0% | +22.2% | 9/9 |
| cycle | 936.79 / 917.38 | +0.1% | +1.5% | 6/9 |
| depth | 3622.78 / 2815.51 | +25.6% | +22.7% | 9/9 |
| limit | 88317.94 / 38314.00 | +55.3% | +56.6% | 9/9 |
| nonfinite | 257.98 / 264.41 | -0.2% | -1.0% | 3/9 |
| invalid-utf8 | 486.25 / 489.66 | +0.4% | -0.6% | 2/9 |

Every nontrivial table/function workload improved beyond the measured
control variation. Scalar, empty, cycle and immediate error cases
remain around parity where most cost is the unchanged host/stack path.
No universal speedup is claimed for those trivial cases. The candidate
won 293 of 378 pairs across the two retained trials. No real song
service or network request was made.

Saved source, harness, raw samples and executable:
`target/json-lua-broadcast-ab` (`old-live-sources.rs`, `src/old.rs`,
`control.csv`, `candidate-1.csv`, `retained.csv`).

```powershell
cargo build --release --offline --manifest-path target/json-lua-broadcast-ab/Cargo.toml --target-dir target/json-lua-broadcast-ab/build
& target/json-lua-broadcast-ab/build/release/lua-broadcast-ab.exe
cargo build --release --offline --manifest-path target/json-lua-broadcast-ab/Cargo.toml --target-dir target/json-lua-broadcast-ab/build --features native
& target/json-lua-broadcast-ab/build/release/lua-broadcast-ab.exe
```

## Validation

The isolated reference suite retains the preceding Serde stack encoder and
imports the actual native module. It checks exact bytes and diagnostics
on the same VM values, supports dense and mixed generated tables of every
size from zero to 256, tests signed zero and integer/float representation,
UTF-8 strings, function/actor values, collisions, cycles, and diagnostic
precedence. Existing application reference tests convert the native value
back to the retained comparison representation only at their test boundary;
the production capture does not convert back to Serde.

- Both isolated Lua/Serde differential tests passed (over 500 generated
  tables plus fixed success/error cases).
- Nine targeted live-scene broadcast tests passed, covering omitted versus
  explicit nil, nested/queued broadcasts, function metadata, listener
  mutation, and application-specific message shapes.
- The broader 152-case unit_live suite passed 141 and failed 11. Rebuilding
  the exact preceding capture, public payload type and unit_live tests and
  running all 152 reproduced the identical 141 passes / 11 failures.
  They concern existing draw-frame, transform, foreground-clock and
  gameplay-stat mismatches. The candidate source files were restored
  byte-for-byte. The baseline used opt-level 0 for the test executable
  only to shorten compilation, not for the runtime dependency. Logs:
  target/json-lua-broadcast-ab/baseline-live-suite.log and
  target/json-lua-broadcast-ab/live-suite-failures.log.
- Locked offline workspace checking, the application semantic-parity test
  compilation, and the live_scene, live_compiler and live_gameplay test
  compilation passed.
- Both targeted architecture-boundary tests passed.