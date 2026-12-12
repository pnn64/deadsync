# Thread randomness and pack shuffles

The comparison uses `rand` 0.10.5 from the lockfile at `22cf4e57e`. All four
callers now use the workspace crate `deadlib-random`, with no Cargo dependencies.
The workspace lockfile loses `rand`, `rand_core`, `chacha20` and `cpufeatures`.
No external package was added. Other consumers still use `getrandom`.

| Normal external package versions for deadsync | Before | After |
|---|---:|---:|
| Windows x64 | 58 | 52 |
| Linux x64 | 114 | 110 |
| FreeBSD x64 | 114 | 110 |
| macOS ARM64 | 80 | 75 |

## Compatibility

The thread stream uses ChaCha12 with a fresh 32-byte OS key, zero initial
counter and nonce, four blocks per refill, and a new key after 1,024 blocks
(64 KiB). The state lives inline in thread-local storage. UUID generation
still draws directly from the OS through the same shared source file. The
Windows 7 target uses SystemFunction036. Failure to obtain entropy panics.

A u16 consumes a whole word. A u64 consumes two words in little-endian order.
The updater and GrooveStats use all 128 bits, including the positions that
would hold version and variant bits in a UUID. The GIF and jitter calculations
retain their original modulo operations. The pack search still shuffles in
ascending order. It caches the products for groups of at least three swaps,
then handles pairs and single swaps directly. A partial group consumes the
same draw as its full group.

For each configuration the isolated checker compares both the portable core
and the selected implementation to the locked StdRng across 16 complete keys
(262,144 words). It checks the real reseed boundary and verifies the next word
against the fresh key. It also compares 1,024 mixed streams at every starting
word offset, the Twitch and workshop strings, and 8,448 permutations including
the next draw. Very large shuffle tests start both generators at block 1,028
in the test harness to compare an uninterrupted key through the transition at
65,536. The maximum tested length is 100,000. The separate path for slices of
at least 2^32 - 1 elements was not exercised end to end.

## Heap use

The allocation build counts Rust global allocator calls, initial bytes,
positive realloc growth and peak live bytes. Shared counters run separately
from cycle timing. Values are per operation on Windows x64. The old NICK
formatter varies with decimal length. Its mean growth across the five
configurations was 27.73 to 27.84 bytes. All five configurations had zero
new reallocations and zero new growth on every measured operation.

| Operation | Calls old/new | Initial bytes old/new | Reallocs old/new | Growth bytes old/new | Peak bytes old/new |
|---|---:|---:|---:|---:|---:|
| First draw on a thread | 1 / 0 | 336 / 0 | 0 / 0 | 0 / 0 | 336 / 0 |
| Next 16,384 words including reseed | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| Warm draws and in-place shuffles | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| Twitch NICK command | 2 / 1 | 32 / 32 | 1.769 / 0 | 27.842 / 0 | 64 / 32 |
| Workshop stage name | 1 / 1 | 20 / 26 | 1 / 0 | 20 / 0 | 40 / 26 |
| Workshop backup name | 1 / 1 | 34 / 33 | 0 / 0 | 0 / 0 | 34 / 33 |
| Updater token or QR ID | 1 / 1 | 32 / 32 | 0 / 0 | 0 / 0 | 32 / 32 |

The new workshop stage name reserves its full 26 bytes up front. The old
buffer grew from 20 to 40. Only the original cold draw retained heap storage
after the batch. The new state occupies fixed thread-local storage.

## Measurements

The host was an Intel Xeon E5-2696 v4. The Windows builds used Rust 1.100.0
and 1.102.0-nightly (Windows 7 target). Debian under WSL used Rust 1.100.1
on logical CPU 6. The Windows 7 target ran on the current Windows host.
SSE2 runs force both fallback paths on the same processor. Results cover
these x64 configurations only.

Each row reports the median per operation over 32 alternating paired batches,
compiled with opt-level 3, LTO and panic abort. Cycle wins count pairs where
the new implementation used fewer cycles. Windows measures scheduled thread
cycles with QueryThreadCycleTime. Linux measures user-space hardware cycles
with perf_event_open. Timing includes periodic OS reseeds and excludes
first-use setup. Output string rows include formatting. Shuffle rows use
prebuilt index or candidate-shaped arrays with the same fields as pack search.
The GIF benchmark uses a runtime divisor of 37. These are operation costs,
independent of file I/O, network latency or frame rendering.

### Windows x64

| Operation | Old cycles | New cycles | Change | Old ns | New ns | Cycle wins |
|---|---:|---:|---:|---:|---:|---:|
| Twitch jitter | 16.2 | 9.1 | -43.7% | 7.40 | 4.18 | 32/32 |
| u32 draw | 12.9 | 8.8 | -31.7% | 5.90 | 4.05 | 32/32 |
| Song seed (u64) | 20.6 | 11.8 | -42.7% | 9.42 | 5.40 | 32/32 |
| GIF index | 39.9 | 29.9 | -25.1% | 18.21 | 13.74 | 32/32 |
| Twitch NICK command | 891.9 | 265.3 | -70.3% | 407.14 | 121.01 | 32/32 |
| Workshop stage name | 511.6 | 245.0 | -52.1% | 233.43 | 111.89 | 32/32 |
| Workshop backup name | 275.9 | 243.4 | -11.8% | 125.87 | 111.11 | 31/32 |
| Updater token | 1,057.9 | 230.0 | -78.3% | 482.95 | 104.87 | 32/32 |
| QR login ID | 1,035.2 | 225.7 | -78.2% | 472.50 | 102.93 | 32/32 |
| Indices, 8 | 170.8 | 115.2 | -32.5% | 77.91 | 52.65 | 32/32 |
| Indices, 32 | 521.3 | 406.9 | -21.9% | 237.84 | 185.66 | 31/32 |
| Indices, 128 | 2,052.1 | 1,441.1 | -29.8% | 936.28 | 657.93 | 32/32 |
| Indices, 1024 | 17,126.1 | 10,558.3 | -38.3% | 7,816.41 | 4,817.58 | 32/32 |
| Indices, 4096 | 69,348.3 | 42,262.3 | -39.1% | 31,710.94 | 19,304.69 | 32/32 |
| Indices, 10000 | 163,882.1 | 96,702.4 | -41.0% | 74,809.62 | 44,138.46 | 32/32 |
| Candidates, 32 | 755.5 | 676.5 | -10.5% | 344.85 | 308.61 | 31/32 |
| Candidates, 512 | 13,600.9 | 11,988.9 | -11.9% | 6,209.57 | 5,477.34 | 32/32 |
| Candidates, 4096 | 133,670.4 | 115,848.0 | -13.3% | 61,007.81 | 52,919.53 | 32/32 |

### Linux x64 under WSL

| Operation | Old cycles | New cycles | Change | Old ns | New ns | Cycle wins |
|---|---:|---:|---:|---:|---:|---:|
| Twitch jitter | 17.3 | 11.6 | -33.3% | 6.46 | 4.42 | 32/32 |
| u32 draw | 14.2 | 11.2 | -21.3% | 5.24 | 4.14 | 32/32 |
| Song seed (u64) | 34.1 | 18.4 | -46.1% | 12.25 | 6.75 | 32/32 |
| GIF index | 47.3 | 39.3 | -17.0% | 17.23 | 14.85 | 32/32 |
| Twitch NICK command | 529.3 | 181.8 | -65.7% | 191.71 | 68.03 | 32/32 |
| Workshop stage name | 342.7 | 157.8 | -53.9% | 126.49 | 58.80 | 32/32 |
| Workshop backup name | 187.3 | 156.6 | -16.4% | 70.62 | 59.11 | 32/32 |
| Updater token | 1,198.5 | 151.7 | -87.3% | 452.70 | 57.73 | 32/32 |
| QR login ID | 1,227.8 | 151.5 | -87.7% | 461.58 | 57.36 | 32/32 |
| Indices, 8 | 174.2 | 138.5 | -20.5% | 65.18 | 51.71 | 32/32 |
| Indices, 32 | 629.1 | 519.5 | -17.4% | 238.68 | 197.58 | 32/32 |
| Indices, 128 | 2,493.3 | 1,952.1 | -21.7% | 938.12 | 744.42 | 32/32 |
| Indices, 1024 | 20,343.7 | 15,336.4 | -24.6% | 7,743.84 | 5,812.17 | 32/32 |
| Indices, 4096 | 86,012.5 | 55,585.8 | -35.4% | 31,987.45 | 21,270.19 | 32/32 |
| Indices, 10000 | 209,109.2 | 126,648.5 | -39.4% | 78,411.13 | 47,700.44 | 32/32 |
| Candidates, 32 | 923.4 | 861.9 | -6.7% | 344.12 | 322.11 | 32/32 |
| Candidates, 512 | 16,587.3 | 14,908.4 | -10.1% | 6,126.10 | 5,520.94 | 32/32 |
| Candidates, 4096 | 175,587.8 | 158,077.0 | -10.0% | 65,033.70 | 58,695.54 | 32/32 |

### Windows 7 x64 target on the Windows host

| Operation | Old cycles | New cycles | Change | Old ns | New ns | Cycle wins |
|---|---:|---:|---:|---:|---:|---:|
| Twitch jitter | 16.7 | 9.5 | -43.2% | 7.65 | 4.35 | 32/32 |
| u32 draw | 13.1 | 8.7 | -33.8% | 6.00 | 3.97 | 32/32 |
| Song seed (u64) | 21.6 | 11.5 | -46.6% | 9.87 | 5.26 | 32/32 |
| GIF index | 38.9 | 31.9 | -18.0% | 17.78 | 14.57 | 30/32 |
| Twitch NICK command | 903.3 | 263.8 | -70.8% | 412.04 | 120.37 | 32/32 |
| Workshop stage name | 496.7 | 243.0 | -51.1% | 226.66 | 110.89 | 32/32 |
| Workshop backup name | 274.6 | 241.5 | -12.1% | 125.28 | 110.31 | 32/32 |
| Updater token | 1,058.8 | 235.2 | -77.8% | 483.13 | 107.57 | 32/32 |
| QR login ID | 1,050.4 | 239.7 | -77.2% | 479.22 | 109.54 | 32/32 |
| Indices, 8 | 201.2 | 119.3 | -40.7% | 91.79 | 54.46 | 32/32 |
| Indices, 32 | 764.5 | 419.5 | -45.1% | 348.72 | 191.29 | 32/32 |
| Indices, 128 | 2,825.2 | 1,432.6 | -49.3% | 1,288.84 | 653.96 | 32/32 |
| Indices, 1024 | 21,697.9 | 11,850.4 | -45.4% | 9,945.70 | 5,416.41 | 32/32 |
| Indices, 4096 | 87,386.7 | 43,845.1 | -49.8% | 39,904.69 | 20,021.09 | 32/32 |
| Indices, 10000 | 212,556.2 | 100,851.8 | -52.6% | 96,971.15 | 46,073.08 | 32/32 |
| Candidates, 32 | 1,076.3 | 684.5 | -36.4% | 491.01 | 312.43 | 32/32 |
| Candidates, 512 | 18,061.2 | 11,478.1 | -36.4% | 8,242.19 | 5,243.36 | 32/32 |
| Candidates, 4096 | 182,399.4 | 114,544.7 | -37.2% | 83,228.91 | 52,309.38 | 32/32 |

### Windows x64 with SSE2 forced

| Operation | Old cycles | New cycles | Change | Old ns | New ns | Cycle wins |
|---|---:|---:|---:|---:|---:|---:|
| Twitch jitter | 18.3 | 13.0 | -28.9% | 8.34 | 5.93 | 32/32 |
| u32 draw | 16.0 | 12.6 | -21.1% | 7.30 | 5.78 | 32/32 |
| Song seed (u64) | 26.4 | 20.4 | -22.7% | 12.08 | 9.37 | 32/32 |
| GIF index | 46.4 | 40.5 | -12.6% | 21.21 | 18.54 | 32/32 |
| Twitch NICK command | 954.8 | 294.5 | -69.2% | 435.64 | 134.34 | 32/32 |
| Workshop stage name | 522.2 | 264.7 | -49.3% | 238.30 | 120.81 | 32/32 |
| Workshop backup name | 285.8 | 263.9 | -7.6% | 130.49 | 120.82 | 31/32 |
| Updater token | 1,163.5 | 250.1 | -78.5% | 530.98 | 114.29 | 32/32 |
| QR login ID | 1,138.8 | 247.8 | -78.2% | 519.64 | 113.09 | 32/32 |
| Indices, 8 | 141.1 | 121.7 | -13.7% | 64.35 | 55.55 | 30/32 |
| Indices, 32 | 527.1 | 433.5 | -17.7% | 240.99 | 198.17 | 32/32 |
| Indices, 128 | 2,132.7 | 1,629.3 | -23.6% | 974.41 | 744.97 | 32/32 |
| Indices, 1024 | 17,180.6 | 12,118.4 | -29.5% | 7,840.23 | 5,530.08 | 32/32 |
| Indices, 4096 | 75,098.1 | 48,339.7 | -35.6% | 34,282.03 | 22,078.91 | 32/32 |
| Indices, 10000 | 184,730.3 | 116,461.6 | -37.0% | 84,292.31 | 53,244.23 | 32/32 |
| Candidates, 32 | 753.2 | 712.0 | -5.5% | 343.99 | 325.84 | 28/32 |
| Candidates, 512 | 13,890.7 | 12,472.5 | -10.2% | 6,337.99 | 5,711.43 | 31/32 |
| Candidates, 4096 | 141,126.5 | 123,422.4 | -12.5% | 64,553.12 | 56,310.94 | 28/32 |

### Linux x64 under WSL with SSE2 forced

| Operation | Old cycles | New cycles | Change | Old ns | New ns | Cycle wins |
|---|---:|---:|---:|---:|---:|---:|
| Twitch jitter | 21.0 | 16.3 | -22.2% | 8.10 | 6.18 | 32/32 |
| u32 draw | 17.9 | 16.3 | -8.4% | 6.80 | 6.36 | 32/32 |
| Song seed (u64) | 30.5 | 25.9 | -15.0% | 11.73 | 9.93 | 32/32 |
| GIF index | 53.8 | 49.0 | -9.1% | 20.61 | 19.02 | 32/32 |
| Twitch NICK command | 542.2 | 188.6 | -65.2% | 206.61 | 71.04 | 32/32 |
| Workshop stage name | 339.2 | 166.6 | -50.9% | 131.17 | 62.93 | 32/32 |
| Workshop backup name | 199.6 | 165.6 | -17.0% | 75.51 | 61.35 | 32/32 |
| Updater token | 1,216.2 | 171.9 | -85.9% | 453.79 | 66.17 | 32/32 |
| QR login ID | 1,242.4 | 173.4 | -86.0% | 462.19 | 67.21 | 32/32 |
| Indices, 8 | 170.7 | 145.0 | -15.0% | 63.04 | 55.61 | 32/32 |
| Indices, 32 | 648.8 | 546.0 | -15.8% | 244.18 | 205.08 | 32/32 |
| Indices, 128 | 2,567.4 | 2,139.0 | -16.7% | 958.79 | 813.15 | 32/32 |
| Indices, 1024 | 20,703.2 | 17,020.4 | -17.8% | 7,834.49 | 6,406.45 | 32/32 |
| Indices, 4096 | 86,636.2 | 64,547.1 | -25.5% | 33,144.20 | 24,067.23 | 32/32 |
| Indices, 10000 | 209,695.0 | 150,650.2 | -28.2% | 79,351.29 | 57,097.77 | 32/32 |
| Candidates, 32 | 952.4 | 885.6 | -7.0% | 364.63 | 327.38 | 32/32 |
| Candidates, 512 | 17,412.2 | 15,935.6 | -8.5% | 6,400.58 | 5,901.40 | 32/32 |
| Candidates, 4096 | 185,552.6 | 166,490.2 | -10.3% | 68,581.59 | 61,384.51 | 32/32 |

## Reproduction

Run from the checkout with the baseline packages in the Cargo cache.
The harness reads the old lockfile through Git and builds an isolated
workspace under `target/random-reference`. The reference dependency is
confined to that workspace. The checker appends private seed access to its
copy of the source. Normal game builds expose no seeding interface.

```text
python tools/random-reference/run.py --check
python tools/random-reference/run.py --pairs 32
python tools/random-reference/run.py --allocations
```

Append `--sse2` to each command for the x86 fallback comparison. On Windows,
append `--target x86_64-win7-windows-msvc` for the nightly build with build-std.
On Linux, prefix the commands with `taskset -c 6`. Use `--baseline` on timing
runs for a reference-versus-reference noise check.
