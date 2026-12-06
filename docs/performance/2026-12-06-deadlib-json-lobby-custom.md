# Native ordered lobby payloads

The remaining production lobby Serde Value adapter is removed.
`LocalMachineStateFn` now returns a native `OrderedValue<'static>` rather
than a Serde tree. The default provider remains typed and does not build
a dynamic tree. The custom provider retains the ability to return any
JSON shape, including scalar/array payloads, arbitrary insertion-ordered
object fields, nulls, signed zero and nonfinite-to-null numeric conversion.
The event envelopes, create/join/update messages and signature cache
use the native value directly. Callback invocation, command dispatch,
cache state transitions and the typed state path are unchanged.

`OrderedValue` now supports compact and pretty `Encode`, primitive
conversions, `object` construction with last-wins duplicate replacement
at the first key position, cloning, and `into_owned` for parsed documents
that must outlive their input. Static keys and strings can remain borrowed
without allocation. Constructed objects use the same dense vector with a
hash-index spill for large objects as parsed objects; the raw Object variant
expects unique keys. Its original parsed representation and reader are
unchanged. The writer uses existing scalar/escaping kernels and iterates
the dense ordered entries. Bounded object capacity hints help wide objects
and long escaped names without changing scalar or array reservations.

The online crate's only remaining direct Serde JSON dependency is a
dev-dependency for independent test assertions. Its normal dependency
list contains neither serde nor serde_json. The codec has no dependencies.

## Performance

Baseline `39bf47524908336d9552e9451a8d699d615cd82e`: the actual preceding
native outbound writer's Serde Value adapter, not the much older original
Serde serializer. Serde 1.0.229, serde_json 1.0.154 with
`float_roundtrip,preserve_order` and indexmap 2.14.2. Rust 1.100.0,
Windows x86-64 MSVC, static CRT, fat LTO, Intel Xeon E5-2696 v4, pinned
to logical CPU 8. Seven synthetic shapes, six full operations each;
nine alternating-order pairs per workload per trial. Prebuilt cases
serialize from equivalent already-created values (including reusable
signature-cache scratch); build/update additionally constructs and
destroys the whole old/native custom payload each time, starting from
borrowed inputs. Exact outputs and cache results checked before timing.
No live network or service requests.

The old/old control paired median changes ranged from -3.6% to +2.4%.
The first direct writer candidate improved substantial payloads but not
all long escaped cases. A bounded wider-object reservation improved them;
additional scalar/array reservation logic, split compact dispatch,
literal-update specialization and forced inlining were tested and rejected
because one or more small prebuilt operations regressed. An opaque object
wrapper also changed earlier inbound code generation, resulting in a
measured regression. The retained implementation leaves the preceding
parsed value representation and reader unchanged, uses a single
compile-time pretty/compact dispatch and only adjusts reservations
for nonempty objects.

Second trial median build/update nanoseconds and paired median
elapsed-time reductions for both retained trials (positive means faster):

| Payload | Build/update previous / native (ns) | Build/update | Prebuilt update | Signature | Event | Join | Reusable cache |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Empty object | 84.64 / 83.76 | +4.2% / +0.3% | +4.8% / +1.2% | +5.2% / -0.9% | +8.0% / +5.9% | +10.2% / +8.8% | +6.6% / +1.9% |
| Null scalar | 79.59 / 81.48 | -0.5% / -3.4% | +0.5% / -1.2% | +0.7% / -0.9% | +8.2% / +11.1% | +10.6% / +11.6% | -2.6% / +5.1% |
| Small custom nested | 1126.22 / 576.47 | +51.8% / +50.9% | +8.5% / +4.6% | +5.0% / +7.1% | +11.1% / +11.1% | +4.2% / +3.1% | +13.2% / +13.8% |
| Two players, full stats | 15544.39 / 2561.33 | +83.4% / +83.4% | +7.3% / +8.8% | +12.3% / +6.4% | +12.5% / +11.1% | +6.1% / +9.5% | +6.4% / +7.9% |
| 100 array objects | 87265.20 / 33846.60 | +61.8% / +61.2% | +7.4% / +6.4% | +5.1% / +7.0% | +15.8% / +15.7% | +4.1% / +1.7% | +4.4% / +5.9% |
| 128 object keys | 95333.50 / 61817.00 | +37.5% / +35.2% | +12.6% / +6.0% | +14.2% / +9.5% | +20.3% / +16.4% | +8.5% / +16.6% | +8.5% / +5.9% |
| Long escaped name | 6622.67 / 6037.00 | +11.1% / +8.4% | +9.6% / +9.9% | +8.7% / +13.4% | +9.8% / +8.7% | +9.1% / +7.7% | -1.5% / -1.0% |

The realistic/custom data construction operations improved strongly:
small, two-player, wide array/object and long escaped cases improved in
both trials. Prebuilt operations on nontrivial payloads improved or stayed
within control variation. Empty and null scalar payloads and the long
escaped cache show some small changes in either direction, all within
control variation; no universal speedup is claimed for these trivial
or unchanged-cost cases. The native implementation won 651 of
756 timed pairs across the two retained trials.

Separate regression controls compare the preceding native inbound reader
(archived codec compiled side by side) and typed machine writer against
the retained implementation: 19 inbound workloads had paired median
changes of -2.1% to +3.1%; nine typed update/signature/cache
workloads changed by -3.2% to +0.6%. These are within the old/old
variation, so the previously accepted reader and default typed writer
are retained without a measured material regression.

Saved sources/harness, release executables and raw samples are in
`target/json-lobby-custom-ab`: `control.csv`, `candidate-1.csv` through
`candidate-8.csv`, `confirmation.csv` (rejected experiments),
`candidate-9.csv` and `retained.csv` (retained), `inbound-control.csv`
and `typed-control.csv` (before restoring the reader), and
`inbound-control-2.csv`, `typed-control-2.csv` (retained).

```powershell
cargo build --release --offline --manifest-path target/json-lobby-custom-ab/Cargo.toml --target-dir target/json-lobby-custom-ab/build --bin lobby-custom-ab
& target/json-lobby-custom-ab/build/release/lobby-custom-ab.exe
cargo build --release --offline --manifest-path target/json-lobby-custom-ab/Cargo.toml --target-dir target/json-lobby-custom-ab/build --features native --bins
& target/json-lobby-custom-ab/build/release/lobby-custom-ab.exe
& target/json-lobby-custom-ab/build/release/inbound-control.exe
& target/json-lobby-custom-ab/build/release/typed-control.exe
```

## Validation

The isolated ordered reference tests construct the same old/native values
independently and compare exact compact/pretty and full event bytes, all
machine message shapes and signature-cache transitions. Added tests for
programmatic duplicate fields in wide objects, detached borrowed documents,
and 10,000 f32 bit patterns including signed zero and nonfinite values.
The application tests exercise the native custom provider and default
typed path, while checking the resulting JSON with Serde as a test-only
reference.

- All 42 native codec tests and strict codec Clippy passed.
- 13 ordered lobby reference tests and 14 default sorted-value/typed
  reference tests passed.
- All 53 lobby application tests, locked offline workspace compilation,
  and six targeted architecture tests passed.
- The normal direct dependency listing for deadsync-online contains no
  Serde or serde_json.
- Dependency-free codec metadata compiled for Windows x86/ARM64, Linux
  x86-64/ARM64, macOS ARM64 and FreeBSD x86-64 in addition to the native
  Windows x86-64 build.