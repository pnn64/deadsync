# Native XXH64

`deadlib-hash` provides one-shot and streaming XXH64 without Cargo dependencies or `std`. Callers with a contiguous string can hash it directly without initializing a streaming buffer. The streaming hasher handles short integer writes directly. Noteskin gradient keys feed a slice of native-endian float bytes in one write, and noteskin runtime keys encode their fixed-width hash suffix directly.

## Release comparison

The baseline was `ae1cf781b` with `twox-hash` 2.1.5 and the previous noteskin fingerprinter. Both sides used Rust 1.100.0 on Windows x86-64 with release optimization, fat LTO, and the workspace's static CRT configuration. The harness pinned one logical CPU on an Intel Xeon E5-2696 v4, checked outputs for equality, warmed each workload, and alternated run order across 11 paired samples.

Inputs include repository asset paths, noteskin names, seeded course paths, and synthetic gradient colors and selection maps. The gradient and runtime key timings include allocating and formatting the returned string. The warm-cache ReplayGain case opens and reads the repository's `SRPG10 (loop).ogg` and `in_two (loop).ogg` files in 64 KiB chunks.

| Workload | Median paired time change | Faster pairs |
| --- | ---: | ---: |
| Short names | −58.3% | 11/11 |
| Asset path fingerprints | −21.3% | 11/11 |
| Banner path normalization and hash | −23.1% | 11/11 |
| Seeded course picks | −8.8% | 11/11 |
| Theme geometry hashes through `Hash` | −39.7% | 11/11 |
| Gameplay ratio text key hashing | −90.1% | 11/11 |
| Gameplay mods text key hashing | −64.4% | 11/11 |
| Noteskin gradient texture keys | −46.8% | 11/11 |
| Noteskin runtime selection keys | −28.3% | 11/11 |
| ReplayGain whole-file hashing | −1.2% | 7/11 |

The gameplay text measurements cover hashing their key types in a separate paired run. The complete ReplayGain workload varied around parity across runs. Raw 64 KiB streaming and one-shot controls varied around parity as well. In this series they took 1.2% and 0.7% more time, respectively. Raw one-shot short names took 4.2% less time with 7 faster pairs. Misaligned one-shot lengths took 1.0% more time with 5 faster pairs.

The local measurement bundle and raw results are under `target/deadlib-hash-ab`. Run the following from the repository root.

```powershell
python target/deadlib-hash-ab/prepare.py
cargo build --locked --offline --release --manifest-path target/deadlib-hash-ab/Cargo.toml
target/deadlib-hash-ab/target/release/hash-ab.exe 12
```

## Compatibility

The differential check matched 98,400 input and seed combinations against the pinned implementation, including every length from 0 through 1024, 16 input alignments, and split writes. The crate's tests preserve the former noteskin fingerprints and exercise integer and string `Hash` encodings. Cache keys and deterministic choices retain their existing seeds and byte streams. Cargo's lockfile and dependency graph no longer include `twox-hash`.

The selected hash and consumer suites passed 3,325 tests. The presentation suites passed with one test thread after three parallel profile picker tests ran before shared asset path initialization. The application passed its all-targets check, and the hash crate compiled for 32-bit Windows, ARM64 Windows, Linux and macOS, and bare-metal x86-64.
