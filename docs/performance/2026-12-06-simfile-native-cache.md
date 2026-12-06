# Native simfile cache traits and read path

Baseline `8cc602fa918fc694c17afff917a122e3862c27db`. The simfile
cache and native Steps catalog were deriving both Serde and the native
bincode traits. All 25 Serde derive pairs are unused: the cache writes
and reads native Encode/Decode, with borrowed header/payload writers.
Removing the Serde import, derives and direct dependency preserves every
field, variant, field order, cache version (80), and binary operation.
Neither serde nor serde_derive remains in the isolated simfile normal
dependency tree. The pinned rssp still uses serde_json/serde_core
transitively for its analysis reports.

The initial removal alone reduced compiler work, but a multi-chart
gameplay read benchmark showed small negative paired medians. The
retained candidate also shares the already-open cache file and header
buffer across requested chart reads, including the song Lua timing path.
Each requested payload still seeks to the indexed offset, reads exactly
its encoded length, and decodes the same type; the decoded values own
their data. Duplicate requests retain their existing clone and ordering
behavior. This eliminates repeated file opens and temporary byte buffer
allocations rather than changing the wire format.

## Build performance

Five warm-dependency runs of `cargo check --offline --locked -p deadsync-simfile`
with CARGO_INCREMENTAL=0, touching only cache.rs between runs.
Median seconds: baseline 4.197, derive-only 3.120, final 3.148.
The retained candidate reduces crate check time by 25.0%. This is
compiler performance, not a gameplay frame timing.

## Runtime performance

Rust 1.100.0, Windows x86-64 MSVC, static CRT, fat LTO, Intel Xeon
E5-2696 v4, logical CPU 8. Three generated simfiles (one chart with
32 measures, four charts with 128 measures, and three dense charts
with 768 measures) are parsed by the actual application parser.
The release harness runs production cache write, metadata read,
and gameplay chart load; chart requests are in reverse order.
Filesystem operations are warm and use the same paths and persistent
source files in all runs. Both releases compare full native serialized
song data, complete cache file bytes, and Debug output of song/gameplay
data with the baseline before timing. Cache writes include allocation,
directory hash, file creation and all writes; reads include file opens,
native decoding, and conversion to application data. Parsing and
fixture setup are not timed.

Seven alternating old/old pairs establish control; each retained trial
uses nine alternating old/new pairs. Old/old paired median variation
across all measured operations was -3.1% to +4.3%. Positive percentages
indicate reduced elapsed time. Second trial per-operation medians:

| Workload | Previous / native (us) | Old/old | Native trials 1/2 |
| --- | ---: | ---: | ---: |
| short write | 1272.82 / 1154.56 | -1.4% | -1.6% / +7.4% |
| short metadata | 76.07 / 78.44 | -1.5% | +3.8% / -0.4% |
| short gameplay | 153.01 / 108.93 | +2.0% | +29.0% / +29.6% |
| pack write | 7532.10 / 7358.00 | -1.4% | -1.0% / +0.1% |
| pack metadata | 85.49 / 88.30 | +2.2% | +1.6% / -0.3% |
| pack gameplay | 624.98 / 392.24 | -0.6% | +42.0% / +39.4% |
| dense write | 8310.09 / 8346.15 | +1.6% | -0.1% / -3.5% |
| dense metadata | 96.70 / 91.39 | +2.4% | +0.1% / +5.5% |
| dense gameplay | 2286.78 / 2066.12 | +1.5% | +8.5% / +8.6% |

All three production gameplay read workloads improved in both trials.
Write and metadata paths remain approximately at parity within observed
control variation. The benchmark measures specific cache operations,
not entire library loading or gameplay frame time.

The harness also times full SerializableSongData encoding and decoding,
which is not the production cache representation (the complete value is
encoded only in simfile tests). Full-song encoding of the medium fixture
was about twice as slow in the mixed-workload executable after
the reader change, although its Encode implementation was unchanged.
Adding no-inline boundaries for the reader did not resolve it and was
rejected. An isolated paired executable, using the exact prior crate
source and retained native crate together and testing only full-song
encoding with matched warmup and alternating order, did not reproduce
the large difference. Shared dependency features are unified in this
isolated check. Nine pairs, median previous/native microseconds and
paired median reductions: short 4.63/4.67 (-0.1%), pack 62.89/65.11
(-3.7%), dense 490.38/499.91 (-1.1%). The mixed-workload effect is
retained in the raw results rather than presented as a production
cache-encode regression or hidden. Other full-song decode cases were
within or close to control, with dense decode faster in the mixed
benchmark. No serialization layout or field conversion was changed.

Saved harness, fixtures, exact baseline data, release executables, and
samples: `target/simfile-serde-ab`. Key sample files:
`check-baseline.txt`, `check-candidate.txt`, `check-final.txt`,
`control.csv`, `derive-only-1.csv`, `derive-only-2.csv`,
`final-1.csv`, `final-2.csv`, `isolated-1.csv` (rejected no-inline
candidate), and `encode-isolated.csv`. The isolated encoding harness
and prior crate snapshot are in `encode-isolated/`.

## Validation

- All 275 simfile tests passed: 270 unit tests and five integration
  tests. The new cache-reader regression covers non-sequential
  short/long payloads, duplicate requests, missing chart indices,
  and a truncated final payload following a larger scratch read.
  Existing cache tests cover header validation, freshness, metadata
  and ownership, authored Steps, Lua timing, and reload behavior.
- All three benchmark fixtures match the exact previous native bytes,
  full cache bytes, and decoded metadata/gameplay Debug output.
- Three targeted architecture tests passed, including the new guard
  against direct Serde/Serde JSON dependencies and derives.
- Locked offline workspace checking and workspace test compilation
  passed. The broader test check discovered two stale JSON migration
  test consumers: the Lua trace replay helper needed a local reference
  module under both standalone and nested harnesses, and the Simply
  Love imported-grade fixture needed to use native typed decoding
  while retaining its original Serde-generated test JSON. Both are
  corrected without changing production behavior or adding a production
  dependency.
