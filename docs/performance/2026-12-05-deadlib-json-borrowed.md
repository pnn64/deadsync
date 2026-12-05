# Native borrowed JSON metadata decoding

This stage extends the typed JSON reader and migrates `deadlib-video`'s
FFprobe fallback. The input lifetime is carried by `Decode<'a>` so an
unescaped `&'a str` is borrowed directly from the FFprobe process output.
Escaped strings cannot be returned as borrowed strings, matching the
original Serde schema. Existing owned device schemas use the same
monomorphized decoder with an erased input lifetime.

`json_decode_struct!` implements mixed required, optional and defaulted
fields with duplicate detection, positional sequence decoding and
unknown-field skipping. Unknown fields are lexically consumed without
constructing a JSON tree, allocating strings or converting numbers.
The ignored-container scanner keeps its first 64 parent kinds in a
bitset and spills only for unusually deep nesting. It preserves the
reference's unbounded ignored-container nesting, ignored numeric
representability rules, escape syntax, and error positions.

The video crate no longer directly depends on Serde or serde_json.
The serializer remains free of normal, build and development
dependencies. FFprobe invocation, dimensions, rate/duration fallbacks,
color conversion, and error handling remain unchanged.

## Release comparison

Baseline: `bd97f7093` (Serde 1.0.229, serde_json 1.0.154, matching the
video manifest's features). Rust 1.100.0, optimized fat LTO, Windows
x86-64 MSVC with static CRT, Intel Xeon E5-2696 v4, logical CPU 8.
The old-vs-old baseline control was measured before changes:
-0.60% for probe output and +1.39% for compact input.

The 14 actual FFprobe outputs were captured from three MPG, three AVI,
five MP4 and three MKV files using the production selection of video
stream/format fields:

```powershell
ffprobe -v error -select_streams v:0 -show_entries "stream=width,height,avg_frame_rate,r_frame_rate,duration,color_space,color_range:format=duration" -of json <video>
```

The release harness builds the exact old schema and current native schema
together, compares parsed results and derived `Info`, and alternates
baseline/candidate timing order. It measures 20,000 sweeps through all
14 inputs per paired sample, including construction and destruction.
The complete metadata workload includes dimension validation and
rounding, frame-rate and duration parsing, and color conversion, not just
JSON tokenization. Negative elapsed-time ratios indicate improvement.

| Workload | Baseline median (us/sweep) | Candidate median (us/sweep) | Median paired change | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Actual FFprobe output, typed decode | 14.091 | 10.835 | -23.01% | 7/9 |
| Actual FFprobe output, complete metadata | 15.559 | 12.245 | -21.31% | 9/9 |
| Compact input, typed decode | 11.632 | 8.306 | -28.06% | 8/9 |
| Compact input, complete metadata | 13.198 | 9.583 | -27.56% | 7/9 |

An independent first nine-pair decoder run found -24.89% and -30.23%,
respectively, with all nine pairs improving. The actual FFprobe subprocess
and file probing are unchanged; the measurements cover processing its
output, not decoding video or launching an external process.
Raw captures, exact old schema, baseline binary and CSV samples are
retained locally under `target/json-video-ab`.

## Correctness

The isolated Serde reference suite compares two captured FFprobe documents
(including all prefixes and single-byte mutations), schema defaults,
required fields, duplicate fields, invalid borrowed strings, ignored
strings/numbers and over 600 nested ignored containers. The existing device
and dynamic JSON corpus tests still pass. Native video tests also check
actual metadata conversion and input borrowing.

```powershell
cargo test --locked --offline -p deadlib-serialize -p deadlib-video -p deadsync-reflex -p deadsync-input-fsr --lib --tests
cargo test --locked --offline --manifest-path tools/json-reference/Cargo.toml --features device-schemas --target-dir target/json-typed-ab/reference-build --test typed --test device_schemas --test probe --test parity
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
```
