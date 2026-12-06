# Native local online caches

The beginner-pack verdicts (`beginner-packs.json`) and download-unlock cache
(`unlocks-cache.json`) now use the dependency-free `deadlib-serialize`.
The existing JSON formats, duplicate-key handling, file reads, directory
creation, temporary-file writes, atomic rename, and cleanup are retained.
The unlock cache still reports exact parse diagnostics; unreadable beginner
caches still mean no verdicts.

For canonical decimal IDs, the beginner reader borrows each JSON key and
projects directly into the numeric map, avoiding an intermediate allocated
string map and its second round of hashing. Every value, even one belonging
to an invalid key, is validated. If an old or manually edited file contains
a valid noncanonical spelling (leading zeroes or plus), it retains separate
raw spellings through the original map projection. Identical raw keys are
last-wins; different spellings of the same integer historically had no
deterministic winner because the string map is randomized.

The initial typed writer was slower for numeric keys and was not retained.
The compact numeric boolean-map writer reserves one output region and emits
the entry directly: four/five-digit IDs use digit pairs, wide integers use
eight-digit suffix blocks, and other keys use the native full-range decimal
formatter. The writer preserves the input map iteration order. Tiny
verdict maps write into a caller-owned 117-byte stack buffer, including all
u64 spellings for up to four entries, with no allocation. Larger maps use
one bounded-by-entry-count output reservation (29 bytes per entry plus the
opening brace). The unlock writer borrows a literal for an empty cache.
The unlock reader reserves a bounded outer-map capacity estimate
(one entry per 128 remaining bytes, at most 1,024 entries). No schema
or malformed-input acceptance rules are changed.

## Release measurement

Baseline `b875894448d879e91cc87887b81a66c0728d970f`: the actual preceding source, Serde 1.0.229 and
serde_json 1.0.154 with float_roundtrip. Rust 1.100.0, Windows x86-64 MSVC,
static CRT, fat LTO, Intel Xeon E5-2696 v4, logical CPU 8. Nine alternating
old/old control pairs and nine alternating old/native pairs for each
candidate. The fixtures use representative pack IDs (mostly four/five
digits with full-width u64 boundary values), URLs, destinations and Unicode
names from the cache schemas. Inputs are generated locally, not downloaded.
Each pair validates the entire returned map or exact JSON bytes before timing.
Allocation, conversion, result consumption and destruction are in the
measurement; the final small verdict writer includes its scratch buffer.

Results below use the retained final candidate. Median per-operation
times are in microseconds, reduction is the median paired time reduction,
and wins are the number of faster pairs. The old/old paired-median control
varied between -2.5% and +4.1%; the one-entry unlock read and unusual
legacy-key case are effectively at parity. Every other workload shows a
positive paired-median improvement beyond that range.

| Workload | Serde / native median (us) | Reduction | Wins |
| --- | ---: | ---: | ---: |
| Beginner verdicts, read, 0 IDs | 0.049 / 0.025 | 51.0% | 9/9 |
| Beginner verdicts, write, 0 IDs | 0.062 / 0.007 | 89.1% | 9/9 |
| Beginner verdicts, read, 2 IDs | 0.544 / 0.245 | 57.2% | 9/9 |
| Beginner verdicts, write, 2 IDs | 0.094 / 0.038 | 60.1% | 9/9 |
| Beginner verdicts, read, 60 IDs | 15.551 / 6.361 | 57.5% | 9/9 |
| Beginner verdicts, write, 60 IDs | 1.040 / 0.405 | 62.9% | 9/9 |
| Beginner verdicts, read, 500 IDs | 142.690 / 53.700 | 61.3% | 9/9 |
| Beginner verdicts, write, 500 IDs | 7.048 / 2.666 | 63.0% | 9/9 |
| Beginner verdicts, read, 5000 IDs | 1188.857 / 455.297 | 63.0% | 9/9 |
| Beginner verdicts, write, 5000 IDs | 86.285 / 34.463 | 59.2% | 9/9 |
| Unlock cache, read, 0 URLs | 0.039 / 0.010 | 73.1% | 9/9 |
| Unlock cache, write, 0 URLs | 0.066 / 0.012 | 82.7% | 9/9 |
| Unlock cache, read, 1 URLs | 0.485 / 0.453 | 2.3% | 7/9 |
| Unlock cache, write, 1 URLs | 0.153 / 0.112 | 24.6% | 9/9 |
| Unlock cache, read, 16 URLs | 10.112 / 8.192 | 16.6% | 9/9 |
| Unlock cache, write, 16 URLs | 2.750 / 1.868 | 30.6% | 9/9 |
| Unlock cache, read, 128 URLs | 102.163 / 89.533 | 11.8% | 8/9 |
| Unlock cache, write, 128 URLs | 26.289 / 16.541 | 34.6% | 9/9 |
| Unlock cache, read, 512 URLs | 696.861 / 608.616 | 12.0% | 9/9 |
| Unlock cache, write, 512 URLs | 165.137 / 127.239 | 20.9% | 9/9 |
| Beginner verdicts, legacy key spellings | 1.360 / 1.303 | 3.7% | 5/9 |
| Beginner verdicts, malformed boolean | 0.710 / 0.508 | 25.8% | 9/9 |

### Actual cache file operations

A separate mode compiles the actual previous and current file-function
bodies, using disposable cache files in the benchmark directory. It
includes UTF-8 file reads, parsing, directory creation, temporary writes,
atomic replacement and allocation. It compares bytes after writes and
maps on reads. Old/old disk controls ranged from -2.0% to +2.5% (paired
medians). The large read workloads and the 60-ID verdict read improve
beyond I/O noise; small atomic writes remain filesystem-bound and are
effectively unchanged. No alteration of durability or I/O semantics was
made for a speedup.

| Actual file operation | Serde / native median (us) | Reduction | Wins |
| --- | ---: | ---: | ---: |
| Beginner verdicts, read, 60 IDs | 107.453 / 96.271 | 11.1% | 9/9 |
| Beginner verdicts, write, 60 IDs | 1266.316 / 1259.086 | 0.0% | 4/9 |
| Beginner verdicts, read, 5000 IDs | 1498.174 / 640.259 | 57.3% | 9/9 |
| Beginner verdicts, write, 5000 IDs | 1476.222 / 1436.773 | 3.8% | 9/9 |
| Unlock cache, read, 16 URLs | 102.713 / 101.195 | 2.6% | 7/9 |
| Unlock cache, write, 16 URLs | 1259.623 / 1243.673 | 0.2% | 5/9 |
| Unlock cache, read, 512 URLs | 893.596 / 831.599 | 7.2% | 9/9 |
| Unlock cache, write, 512 URLs | 1654.389 / 1641.294 | 1.8% | 5/9 |

Raw samples, original sources, complete A/B harness and executables are
retained in `target/json-local-caches-ab`: `control.csv`, `candidate-1.csv`
through `candidate-5.csv`, `tiny-6.csv`, `tiny-7.csv`, `final.csv`,
`disk-control.csv`, `disk-native.csv`, `baseline.exe`, `native.exe`.

```powershell
cargo build --release --offline --manifest-path target/json-local-caches-ab/Cargo.toml --target-dir target/json-local-caches-ab/build
& target/json-local-caches-ab/build/release/local-caches-ab.exe
& target/json-local-caches-ab/build/release/local-caches-ab.exe disk
cargo build --release --offline --manifest-path target/json-local-caches-ab/Cargo.toml --target-dir target/json-local-caches-ab/build --features native
& target/json-local-caches-ab/build/release/local-caches-ab.exe
& target/json-local-caches-ab/build/release/local-caches-ab.exe disk
```

## Validation

The native map formatter is checked with exact compact output, pretty
output, append into an existing string and insufficient scratch storage.
The isolated reference tests use the actual production codec and original
Serde schemas, including every four/five-digit ID, 10,000 full-width random
IDs, escaped names and aliases, duplicate keys, malformed input prefixes,
byte/character mutations and exact unlock diagnostics.

- 30 native serializer tests and five isolated release reference tests passed.
- Locked offline workspace compilation and compilation of all online tests
  passed. The full online test executable was not run; the disk benchmark
  exercised the actual local cache file functions.
- Strict Clippy for the native serializer, zero-dependency graph check, and
  metadata compilation for six supported Windows, Linux, FreeBSD and macOS
  architecture targets passed.

```powershell
cargo test --locked --offline -p deadlib-serialize --lib --tests
cargo test --release --locked --offline --manifest-path tools/json-reference/Cargo.toml --test local_caches
cargo clippy --locked --offline -p deadlib-serialize --all-targets -- -D warnings
cargo check --workspace --locked --offline
cargo check --locked --offline -p deadsync-online --tests
cargo tree --locked --offline -p deadlib-serialize
```
