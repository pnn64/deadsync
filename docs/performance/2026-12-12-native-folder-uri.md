# Unix folder portal URI conversion

The baseline is `deadlib-platform` at `aef4b1297` with `url` 2.5.9.
The only caller converts the single URI returned by the desktop folder
portal. Normal game dependencies fall from 141 to 114 external package
versions on both Linux and FreeBSD. Windows stays at 58 and Apple Silicon
at 80. The workspace lockfile loses 27 packages and gains none.

## What changed

Previously a general URL parser serialized the entire URL before the
Unix conversion decoded path segments and copied the result into a path.
For ordinary absolute file URIs, the new parser copies the path into the
output buffer once and decodes escapes in place. The other cases normalize
components before decoding. That order matters when an escaped slash
precedes a parent segment. The portal and Zenity keep the same final
absolute-path and NUL checks.

The paired test compared 1,120,470 inputs with zero differences in Unix
path bytes or error messages. It covers scheme and authority combinations,
malformed escapes, all escaped byte values, path normalization, Windows
drive spelling on Unix and one million seeded combinations. It also checks
Unicode substitutions that the old host parser maps to parts of
`localhost` or to the empty string. The implementation is scoped to
local folder selection. It never resolves remote domains. The corpus
does not exhaust arbitrary internationalized domain validation.

## Paired release measurements

Linux x86-64 on WSL Debian, Intel Xeon E5-2696 v4, Rust 1.100.1, opt-level 3,
LTO and panic abort. Both implementations run in the same process pinned
to CPU 6. Each measurement includes URI conversion, path validation,
result construction and destruction. The measurements exclude D-Bus,
the UI and time spent selecting a folder. FreeBSD was type-checked with
the D-Bus link name supplied to Cargo because the host has no FreeBSD
D-Bus sysroot. Timing measurements apply only to Linux.

Median per conversion over 32 alternating pairs after warm-up. Cycles count
user-space hardware cycles on the calling thread via perf_event_open.
Wins count pairs with fewer native cycles.

| Input | Old cycles | Native cycles | Change | Old ns | Native ns | Wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Root | 525.7 | 84.3 | -84.0% | 196.5 | 31.7 | 32/32 |
| Hidden directory | 1,550.3 | 644.4 | -58.4% | 582.5 | 240.3 | 32/32 |
| Malformed escapes | 1,020.3 | 192.9 | -81.1% | 385.1 | 72.7 | 32/32 |
| Local directory | 1,387.4 | 192.9 | -86.1% | 525.4 | 72.7 | 32/32 |
| Escaped filename | 1,575.2 | 278.0 | -82.4% | 588.8 | 104.9 | 32/32 |
| Localhost | 1,166.5 | 488.7 | -58.1% | 439.1 | 183.4 | 32/32 |
| Unicode | 1,929.2 | 190.7 | -90.1% | 724.1 | 72.4 | 32/32 |
| Non-UTF-8 bytes | 1,156.0 | 211.7 | -81.7% | 444.6 | 82.8 | 32/32 |
| Dot segments | 1,385.4 | 722.2 | -47.9% | 533.5 | 276.5 | 32/32 |
| Long path | 42,188.5 | 11,715.8 | -72.2% | 16,031.6 | 4,528.1 | 32/32 |
| Remote host | 870.4 | 435.0 | -50.0% | 326.1 | 167.8 | 32/32 |
| Query | 659.5 | 239.3 | -63.7% | 249.0 | 91.4 | 32/32 |
| NUL byte | 953.1 | 159.2 | -83.3% | 361.3 | 61.3 | 32/32 |
| Relative input | 127.0 | 49.2 | -61.3% | 48.1 | 18.5 | 32/32 |
| Invalid host | 455.2 | 260.8 | -42.7% | 170.3 | 98.6 | 32/32 |

## Allocations

Each cell gives the old and new results. A separate run counts Rust allocator
calls on the calling thread. Initial bytes exclude reallocations. Growth
sums positive byte increases across reallocations. Net and peak are byte
deltas for the full warmed batch of up to 1,000 conversions.

| Input | Allocations | Initial bytes | Reallocations | Growth bytes | Batch net | Batch peak |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Root | 4 to 1 | 19 to 2 | 1 to 0 | 8 to 0 | 0 to 0 | 25 to 2 |
| Hidden directory | 4 to 1 | 144 to 36 | 1 to 0 | 41 to 0 | 0 to 0 | 150 to 36 |
| Malformed escapes | 4 to 1 | 58 to 14 | 1 to 0 | 20 to 0 | 0 to 0 | 64 to 14 |
| Local directory | 4 to 1 | 120 to 29 | 1 to 0 | 35 to 0 | 0 to 0 | 126 to 29 |
| Escaped filename | 4 to 1 | 154 to 39 | 1 to 0 | 45 to 0 | 0 to 0 | 160 to 39 |
| Localhost | 4 to 1 | 69 to 15 | 0 to 0 | 0 to 0 | 0 to 0 | 55 to 15 |
| Unicode | 4 to 1 | 192 to 28 | 2 to 0 | 102 to 0 | 0 to 0 | 228 to 28 |
| Non-UTF-8 bytes | 4 to 1 | 82 to 21 | 1 to 0 | 27 to 0 | 0 to 0 | 88 to 21 |
| Dot segments | 4 to 1 | 68 to 32 | 0 to 0 | 0 to 0 | 0 to 0 | 57 to 32 |
| Long path | 4 to 1 | 7,476 to 1,932 | 1 to 0 | 1,938 to 0 | 0 to 0 | 7,482 to 1,932 |
| Remote host | 3 to 1 | 73 to 43 | 0 to 0 | 0 to 0 | 0 to 0 | 67 to 43 |
| Query | 3 to 1 | 88 to 53 | 0 to 0 | 0 to 0 | 0 to 0 | 77 to 53 |
| NUL byte | 5 to 2 | 87 to 58 | 1 to 0 | 15 to 0 | 0 to 0 | 85 to 58 |
| Relative input | 2 to 1 | 39 to 27 | 0 to 0 | 0 to 0 | 0 to 0 | 27 to 27 |
| Invalid host | 2 to 1 | 52 to 33 | 0 to 0 | 0 to 0 | 0 to 0 | 33 to 33 |

## Reproduction

Run from the root with the reference commit available and the original
locked dependencies in the offline Cargo cache. The script creates an
isolated project under `target/url-reference`. Only this comparison project
builds the old URL dependency.

```sh
taskset -c 6 python3 tools/url-reference/run.py --check
taskset -c 6 python3 tools/url-reference/run.py --pairs 32
taskset -c 6 python3 tools/url-reference/run.py --allocations
cargo test --locked -p deadlib-platform
```

Use `--baseline` to run the old implementation on both sides.
