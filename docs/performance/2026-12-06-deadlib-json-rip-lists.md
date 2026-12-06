# Native Rip Packs list and cache sidecar serialization

The `pack-dates.json`, `chart-firsts.json`, and cache sidecar `.meta.json`
formats are now native `deadlib-serialize` readers/writers. Native row
readers preserve optional extra fields, exact integer widths and errors,
duplicate map key behavior and bulk-day tallying of every row. Sidecars retain
field order, omitted optional validators, defaults and exact compact bytes.
Refresh, conditional requests, stale-copy selection, validation, atomic
replacement and temporary-file cleanup are unchanged. Other online JSON
consumers remain on their preceding implementations; the native crate is
still dependency-free.

The initial direct typed migration made chart-first parsing faster but
pack-date parsing was near parity, so additional work was needed. A focused
`Reader::read_u32` / `read_u64` read path recognizes complete nonnegative
integers of up to eight ASCII digits, with eight-digit tokens folded by
word arithmetic and short scalar tokens accumulated without overflow checks.
Any other token (long integers, leading zeros, signs, decimals, exponents,
malformed delimiters) enters the preceding generic typed decoder and keeps
its exact behavior. This specialization is selected only by the dense list
row schemas; the existing generic integer decoder is unchanged. Pack dates
also use a 9.6 KiB compile-time month-start table for ordinary catalogue years
1900?2100. Outlying years and invalid months use the same original civil
arithmetic; overflow days and year-only dates are retained exactly.

## Release comparison

Baseline `d6155a1aa2d6cedf3f0debaf87a3f20f9b929070`, the actual preceding
Serde visitor implementations and sidecar schema, Serde 1.0.229 and
serde_json 1.0.154 with `float_roundtrip`. Rust 1.100.0, Windows x86-64
MSVC, static CRT, release fat LTO, Intel Xeon E5-2696 v4, logical CPU 8.
The old/old control used five alternating pairs and the retained candidate
nine. Timings include JSON decoding, index creation, date conversion,
deduplication, allocation and destruction. Parsed maps and sets are compared
for equality, and output sidecar bytes are checked exactly before timing.

The small inputs are the existing captured service fixtures. Larger inputs
extend those shapes with generated dates, bulk-day groups, unique pack IDs,
unknown and year-only dates, optional appended fields, and folded names from
1,681 local song directories with different credit/pack-ID combinations.
The pack-date catalogue has 9,831 rows (237,997 bytes), and the chart-first
index has 25,000 rows (979,183 bytes). No live requests were made. Changes
are paired median execution-time reductions, not claims about remote latency.

| Workload | Reduction | Serde / native median (?s) |
| --- | ---: | ---: |
| Pack dates, captured small | 29.0% | 2.255 / 1.579 |
| Pack dates, 100 rows | 31.8% | 19.111 / 13.439 |
| Pack dates, 9,831 rows | 31.0% | 1975.567 / 1386.017 |
| Chart firsts, captured small | 24.1% | 1.275 / 0.995 |
| Chart firsts, 100 rows | 24.6% | 39.935 / 30.355 |
| Chart firsts, 25,000 rows | 19.4% | 13723.237 / 11112.312 |
| Minimal sidecar decode | 6.0% | 0.086 / 0.081 |
| Minimal sidecar encode | 10.7% | 0.094 / 0.084 |
| Full sidecar decode | 44.0% | 0.590 / 0.331 |
| Full sidecar encode | 17.2% | 0.176 / 0.141 |
| Read and decode full pack dates | 25.2% | 2148.855 / 1620.955 |
| Read and decode full chart firsts | 20.0% | 13353.913 / 10546.375 |

All twelve retained workloads were faster in all nine pairs. The old/old
control varied between -6.1% and +3.1%; full list controls were +3.1% and
+0.4%. The direct typed candidate and the date-table-only candidate were
recorded before retaining the short-integer path.

### Actual cache operations

A second harness compiles the actual previous and native `read_copy` and
`write_meta` bodies. Both read the same generated list and sidecar and use
the same disposable sidecar path for atomic writes. No runtime cache files
are changed. Old/old controls: -1.6% full pack-date read, -3.6% full chart-first
read, +0.5% sidecar write. The native comparison was run twice:

| Actual operation | Trial 1 change | Trial 2 change |
| --- | ---: | ---: |
| Read full pack-date cache including sidecar | -22.5% | -22.5% |
| Read full chart-first cache including sidecar | -15.0% | -11.1% |
| Atomic sidecar write | +1.1% | +0.2% |

Both full cache reads improved in every pair of both trials. Sidecar writes
remain filesystem-limited, with variation around the unchanged I/O control;
no file-write speedup is claimed. The serializer is faster and emits the
same bytes into the existing atomic write function.

Raw measurements, source snapshots, generated inputs and complete A/B
harnesses are retained locally in `target/json-rip-lists-ab`:
`baseline.csv`, `candidate.csv`, `table.csv`, `short.csv` (retained),
`disk-baseline.csv`, `disk-candidate.csv`, `disk-final.csv`. The retained
codec executable is `short.exe` and actual cache harness `disk-candidate.exe`
with `9 disk`.

## Validation

- 29 native codec tests, including 50,000 independently varied unsigned
  values plus malformed/overflow/decimal and delimiter boundaries compared
  directly with the generic integer decoder.
- 22 list/cache/author module tests (actual source modules linked to built
  application dependencies), including valid/malformed refreshes, stale
  copy fallback, 304 responses, atomic sidecars and bulk-day thresholds.
- Four isolated reference tests compare exact diagnostics, every captured
  prefix and byte mutations, duplicate row/field semantics, deep ignored
  values, unsigned boundaries and exact sidecar bytes. The native date lookup
  is compared with the original civil arithmetic for over 311,000 dates,
  including overflow days, invalid months, leap years and year-only inputs.
- Full locked offline workspace compilation, strict native serializer Clippy,
  architecture guards, six cross-compilation targets and dependency graph
  checks passed.

```powershell
cargo test --locked --offline -p deadlib-serialize --lib --tests
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --test rip_lists
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
```
