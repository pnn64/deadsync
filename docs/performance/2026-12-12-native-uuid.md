# Native UUID generation for profiles and judgment palettes

The comparison uses `812c6fc5f` with `uuid` 1.29.3 and `sha1_smol` 1.0.1.
The workspace now uses `deadlib-uuid` with no Cargo dependencies. Both
registry packages are gone from the game lockfile. The isolated benchmark
still builds the original versions.

On x64, new profile and palette ID generation used 14.8% fewer Windows
thread cycles and 33.0% fewer Linux user-space cycles. The elapsed time
reduction on Linux was 3.5% because the measurement includes OS randomness.
Converting the usual 16-byte ITGmania identifier used 19.6% fewer cycles
on Windows and 22.8% fewer on Linux. For 1,024-byte Linux inputs, elapsed
time was effectively unchanged.

## Compatibility

- New profiles and palettes get a fresh 16-byte OS draw, the same native
  integer conversion, version 4 and RFC variant bits, then a 36-byte lowercase
  hyphenated string. Windows 7 uses `SystemFunction036`. Other Windows builds
  use `ProcessPrng`. Linux keeps the older-kernel and libc fallback.
- Profile import keeps the namespace `9d3f7c12-4b8e-5a96-b2d1-e7f4a06c83dd`,
  Unicode whitespace trimming, rejection of empty names and ASCII-only case
  folding. For example, `99F55B745304EBCF` still maps to
  `f0b6ee3d-8535-5826-96eb-15fd8ab16ab0`. SHA-1 is private to UUID v5.
  Each block folds the name bytes while copying, leaving the namespace intact.
- The [runner](../../tools/uuid-reference/run.py) compiles both revisions'
  profile functions. It compares binary v5 names, canonical text and profile
  import results at every input length from 0 to 8,192. It also checks
  whitespace, non-ASCII text and embedded nulls, and validates 4,096 random
  IDs using the original parser, version and variant. Random draws differ
  by design. Unit tests check the v4 mask on fixed input bytes, published
  UUID vectors, independent SHA-1 padding fixtures and profile identities.

## Heap per operation

These counts were identical across all five builds. Each cell gives
original / native. A separate instrumented build measures Rust allocation
calls and requested bytes on the benchmark thread, excluding OS internals.
Growth is the sum of positive increases on reallocation. Peak is the extra
live heap above the start of the batch. All measured batches ended with
zero net growth in both implementations.

| Operation | Allocations | Bytes requested | Reallocations | Growth B | Peak B |
|---|---:|---:|---:|---:|---:|
| Format, v4 ID or import through 64 bytes | 1 / 1 | 36 / 36 | 0 / 0 | 0 / 0 | 36 / 36 |
| Binary v5 result | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| Import 65 bytes | 2 / 1 | 101 / 36 | 0 / 0 | 0 / 0 | 65 / 36 |
| Import 1,024 bytes | 2 / 1 | 1,060 / 36 | 0 / 0 | 0 / 0 | 1,024 / 36 |

The original allocated a temporary lowercase string above 64 bytes and
freed it before formatting. The replacement only allocates the returned
string. The profile suite enforces this budget and checks that blank
imports allocate nothing.

## Timing

Both sides ran in the same release binary with optimization level 3,
LTO and panic abort. Tables give the median of 32 warmed-up batch averages
per operation, original / native. Execution order alternated. Changes use
unrounded medians. Wins count pairs in which native used fewer cycles /
less elapsed time. The machine was a Xeon E5-2696 v4. Windows measures
scheduled thread cycles via `QueryThreadCycleTime`. Debian x64 under WSL2
measures user-mode cycles via `perf_event_open` on CPU 6. Compare cycles
within one target only.

`format` returns an owned canonical string. `v4-id` includes the OS call and
formatting shared by profile and palette creation. It excludes unrelated
catalog edits and disk writes. `v5-bytes` hashes a fixed namespace and a
16-byte name without formatting. `import` includes trimming, ASCII folding,
UUID v5 and the output string. `import-trim` has uppercase letters and
surrounding spaces. Other suffixes give the input byte count.

### Windows x64

| Case | Cycles | Change | Elapsed ns | Change | Wins / 32 |
|---|---:|---:|---:|---:|---:|
| format | 231.2 / 162.5 | -29.7% | 105.6 / 74.2 | -29.7% | 32 / 32 |
| v4-id | 465.1 / 396.0 | -14.8% | 212.3 / 180.8 | -14.8% | 32 / 32 |
| v5-bytes | 350.4 / 318.6 | -9.1% | 161.6 / 145.9 | -9.7% | 28 / 28 |
| import-16 | 618.8 / 497.6 | -19.6% | 286.2 / 229.5 | -19.8% | 32 / 32 |
| import-trim | 656.4 / 516.7 | -21.3% | 303.5 / 239.3 | -21.2% | 32 / 32 |
| import-39 | 686.6 / 557.9 | -18.7% | 314.6 / 256.2 | -18.6% | 32 / 32 |
| import-40 | 1,008.3 / 860.0 | -14.7% | 463.4 / 394.3 | -14.9% | 32 / 32 |
| import-64 | 894.1 / 791.3 | -11.5% | 408.0 / 361.5 | -11.4% | 30 / 30 |
| import-65 | 1,000.5 / 778.5 | -22.2% | 457.1 / 355.1 | -22.3% | 31 / 31 |
| import-1024 | 5,395.1 / 5,062.6 | -6.2% | 2,462.5 / 2,311.4 | -6.1% | 19 / 19 |

### Linux x64

| Case | Cycles | Change | Elapsed ns | Change | Wins / 32 |
|---|---:|---:|---:|---:|---:|
| format | 138.2 / 78.7 | -43.1% | 50.0 / 28.5 | -42.9% | 32 / 32 |
| v4-id | 260.5 / 174.6 | -33.0% | 798.3 / 770.6 | -3.5% | 32 / 28 |
| v5-bytes | 476.6 / 429.8 | -9.8% | 175.7 / 157.9 | -10.1% | 31 / 31 |
| import-16 | 659.0 / 508.9 | -22.8% | 240.5 / 182.1 | -24.3% | 32 / 32 |
| import-trim | 679.5 / 524.3 | -22.8% | 248.6 / 192.9 | -22.4% | 32 / 32 |
| import-39 | 688.3 / 548.3 | -20.3% | 228.1 / 181.5 | -20.5% | 32 / 31 |
| import-40 | 1,093.6 / 956.7 | -12.5% | 342.0 / 300.5 | -12.1% | 32 / 32 |
| import-64 | 1,084.5 / 964.1 | -11.1% | 361.9 / 326.2 | -9.9% | 32 / 24 |
| import-65 | 1,122.2 / 971.5 | -13.4% | 404.5 / 343.3 | -15.1% | 32 / 32 |
| import-1024 | 7,373.5 / 7,319.6 | -0.7% | 2,576.9 / 2,572.4 | -0.2% | 31 / 19 |

### Windows x86

| Case | Cycles | Change | Elapsed ns | Change | Wins / 32 |
|---|---:|---:|---:|---:|---:|
| format | 235.2 / 183.7 | -21.9% | 107.5 / 84.0 | -21.9% | 32 / 32 |
| v4-id | 834.1 / 747.2 | -10.4% | 381.2 / 341.2 | -10.5% | 30 / 30 |
| v5-bytes | 398.8 / 293.3 | -26.5% | 182.0 / 134.0 | -26.4% | 32 / 32 |
| import-16 | 663.2 / 484.7 | -26.9% | 302.9 / 221.7 | -26.8% | 32 / 32 |
| import-trim | 660.8 / 484.8 | -26.6% | 301.7 / 221.3 | -26.7% | 32 / 32 |
| import-39 | 677.5 / 519.2 | -23.4% | 309.5 / 237.1 | -23.4% | 32 / 32 |
| import-40 | 966.2 / 794.1 | -17.8% | 442.2 / 362.3 | -18.1% | 32 / 32 |
| import-64 | 971.6 / 772.8 | -20.5% | 443.5 / 352.7 | -20.5% | 32 / 32 |
| import-65 | 1,100.9 / 766.9 | -30.3% | 502.3 / 349.6 | -30.4% | 32 / 32 |
| import-1024 | 5,558.7 / 4,980.0 | -10.4% | 2,551.5 / 2,276.7 | -10.8% | 26 / 26 |

### Windows 7 x64 target

| Case | Cycles | Change | Elapsed ns | Change | Wins / 32 |
|---|---:|---:|---:|---:|---:|
| format | 238.7 / 164.0 | -31.3% | 108.9 / 74.9 | -31.3% | 32 / 32 |
| v4-id | 463.8 / 384.9 | -17.0% | 211.7 / 175.6 | -17.0% | 32 / 32 |
| v5-bytes | 369.7 / 334.3 | -9.6% | 168.8 / 152.6 | -9.6% | 32 / 32 |
| import-16 | 627.3 / 494.9 | -21.1% | 286.2 / 225.7 | -21.1% | 32 / 32 |
| import-trim | 633.5 / 485.9 | -23.3% | 290.1 / 223.3 | -23.0% | 32 / 32 |
| import-39 | 654.1 / 534.8 | -18.2% | 298.9 / 244.3 | -18.3% | 32 / 32 |
| import-40 | 954.0 / 865.9 | -9.2% | 435.6 / 395.5 | -9.2% | 32 / 32 |
| import-64 | 1,010.6 / 897.6 | -11.2% | 462.2 / 410.0 | -11.3% | 31 / 31 |
| import-65 | 1,139.7 / 885.3 | -22.3% | 520.1 / 404.7 | -22.2% | 32 / 32 |
| import-1024 | 5,692.0 / 5,593.4 | -1.7% | 2,597.4 / 2,553.7 | -1.7% | 23 / 23 |

### Windows 7 x86 target

| Case | Cycles | Change | Elapsed ns | Change | Wins / 32 |
|---|---:|---:|---:|---:|---:|
| format | 261.9 / 200.2 | -23.5% | 119.5 / 91.4 | -23.5% | 32 / 32 |
| v4-id | 833.3 / 782.1 | -6.1% | 380.1 / 356.7 | -6.1% | 29 / 29 |
| v5-bytes | 404.7 / 305.0 | -24.6% | 184.7 / 139.3 | -24.6% | 32 / 32 |
| import-16 | 731.5 / 551.4 | -24.6% | 333.9 / 251.6 | -24.7% | 32 / 32 |
| import-trim | 688.2 / 529.8 | -23.0% | 314.1 / 241.7 | -23.0% | 32 / 32 |
| import-39 | 663.8 / 492.3 | -25.8% | 304.3 / 225.0 | -26.1% | 32 / 32 |
| import-40 | 946.7 / 756.7 | -20.1% | 433.6 / 346.5 | -20.1% | 32 / 32 |
| import-64 | 1,020.0 / 820.5 | -19.6% | 465.5 / 374.4 | -19.6% | 32 / 32 |
| import-65 | 1,185.9 / 862.5 | -27.3% | 541.1 / 394.2 | -27.1% | 32 / 32 |
| import-1024 | 5,548.7 / 4,910.3 | -11.5% | 2,531.7 / 2,245.0 | -11.3% | 29 / 30 |

## Reproduction and limits

Run from the root with the pinned Git commit, toolchains and cached crates
available locally. The runner builds offline under `target/uuid-reference`.
The timing CSV contains batch totals. Divide by `n` for per-operation costs.
Use the same rule for allocations except live delta and peak.

```powershell
py tools/uuid-reference/run.py --pairs 32
py tools/uuid-reference/run.py --allocations
foreach ($target in 'i686-pc-windows-msvc','x86_64-win7-windows-msvc','i686-win7-windows-msvc') {
    py tools/uuid-reference/run.py --target $target --pairs 32
    py tools/uuid-reference/run.py --target $target --allocations
}
cargo test --locked -p deadlib-uuid -p deadsync-profile -p deadsync-config -- --test-threads=1
```

```sh
export CARGO_TARGET_DIR=~/deadsync-uuid-reference
taskset -c 6 python3 tools/uuid-reference/run.py --pairs 32
taskset -c 6 python3 tools/uuid-reference/run.py --allocations
```

Windows used Rust 1.100.0 and Linux 1.100.1. The Windows 7 binaries used
nightly 1.102.0 with build-std and ran on the current Windows host. Both
passed `scripts/check-win7-imports.ps1` and imported `SystemFunction036`
without `ProcessPrng`. Actual Windows 7, macOS and FreeBSD runtime performance
remains unmeasured. The profile tests share process-wide state. An initial
parallel Windows run aborted. The documented single-thread run passed.
