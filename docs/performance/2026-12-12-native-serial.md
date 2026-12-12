# Native serial I/O and TeeJUSB polling

The baseline is `a4d401e42` with `serialport` 4.10.1. The replacement uses
`deadlib-serial` with no Cargo dependencies and reuses the last readings buffer
after validating the complete reply in bounded stack storage.

For a 32-sensor poll, the new code used fewer cycles in all 32 paired batches
on both systems. Elapsed time fell 15.8% on Windows and only 0.5% on Linux.
Both versions spent most of the Linux round trip waiting on the pseudo-terminal.
Windows raw I/O and cold discovery had slightly higher medians with mixed
paired results. Neither showed a consistent win in either direction.

## CPU and elapsed time

Each entry is the median of 32 batch averages per operation, before / after.
Percentages use unrounded measurements. Wins count pairs where the new
implementation used fewer cycles / less time. Order alternated after warmup.

The 32-sensor poll includes the request, OS I/O, an in-thread simulated board,
and reply validation. Raw transport omits the protocol parser. Windows used
synchronous pipes and 5,000 round trips per batch. Linux used pseudo-terminals
and 300 round trips per batch. Replay uses memory only. Its two numbers give
the sensor count and maximum bytes per read. Connect replay includes the
initial thresholds and readings in modern mode.

### Windows x64

| Case | Cycles | Change | Elapsed ns | Change | Wins / 32 |
|---|---:|---:|---:|---:|---:|
| poll-32 | 11,203 / 9,438 | -15.8% | 5,126.2 / 4,315.5 | -15.8% | 32 / 32 |
| transport | 8,401 / 8,407 | +0.1% | 3,838.2 / 3,841.1 | +0.1% | 16 / 16 |
| cold-discovery | 11,737,982 / 11,757,919 | +0.2% | 5,369,516.7 / 5,381,416.7 | +0.2% | 18 / 16 |
| discovery | 11,797,613 / 482,882 | -95.9% | 5,424,100.0 / 220,475.0 | -95.9% | 32 / 32 |
| connect-replay-32 | 7,034 / 2,712 | -61.4% | 3,213.7 / 1,238.8 | -61.5% | 32 / 32 |
| replay-4-256 | 650 / 367 | -43.5% | 296.5 / 167.6 | -43.5% | 32 / 32 |
| replay-16-256 | 1,616 / 665 | -58.9% | 738.0 / 303.6 | -58.9% | 32 / 32 |
| replay-32-256 | 2,633 / 976 | -62.9% | 1,203.3 / 446.0 | -62.9% | 32 / 32 |
| replay-32-1 | 15,292 / 14,876 | -2.7% | 6,989.6 / 6,795.0 | -2.8% | 26 / 26 |
| replay-32-12 | 3,553 / 2,149 | -39.5% | 1,622.9 / 981.1 | -39.5% | 32 / 32 |
| replay-255-256 | 15,737 / 6,583 | -58.2% | 7,177.9 / 3,002.8 | -58.2% | 32 / 32 |

### Debian x64 under WSL2

| Case | Cycles | Change | Elapsed ns | Change | Wins / 32 |
|---|---:|---:|---:|---:|---:|
| poll-32 | 14,112 / 9,118 | -35.4% | 138,499.6 / 137,749.6 | -0.5% | 32 / 21 |
| transport | 7,005 / 5,301 | -24.3% | 135,469.5 / 133,660.3 | -1.3% | 32 / 20 |
| discovery | 126,389 / 70,267 | -44.4% | 601,480.5 / 392,058.6 | -34.8% | 32 / 32 |
| connect-replay-32 | 7,260 / 3,301 | -54.5% | 2,187.8 / 992.4 | -54.6% | 32 / 32 |
| replay-4-256 | 645 / 443 | -31.3% | 193.4 / 133.8 | -30.8% | 32 / 32 |
| replay-16-256 | 1,707 / 901 | -47.2% | 524.5 / 280.5 | -46.5% | 32 / 32 |
| replay-32-256 | 3,020 / 1,568 | -48.1% | 907.4 / 478.8 | -47.2% | 32 / 32 |
| replay-32-1 | 13,382 / 12,686 | -5.2% | 3,990.4 / 3,819.9 | -4.3% | 32 / 26 |
| replay-32-12 | 3,702 / 2,551 | -31.1% | 1,157.9 / 809.1 | -30.1% | 32 / 32 |
| replay-255-256 | 20,976 / 10,710 | -48.9% | 6,358.8 / 3,442.9 | -45.9% | 32 / 32 |
| open-clear-close | 1,729 / 1,474 | -14.7% | 11,987.7 / 11,646.1 | -2.8% | 32 / 19 |
| heartbeat | 62 / 53 | -14.4% | 612.5 / 587.3 | -4.1% | 32 / 19 |

Discovery saw one Windows port and no Linux ports. Windows now reuses
setup class identifiers while watching the registry for changes. Each caller
keeps one key and one event until invalidation or thread exit. Each scan still
enumerates devices. Cold discovery resets this cache on every call. It does
not flush the OS caches. Discovery costs will vary with the installed devices.

## Rust heap

Counts and bytes are per operation after warmup, before / after. Initial
bytes exclude reallocations. Growth sums positive size changes on reallocation.
Peak is the maximum additional live bytes above the start of the batch.
The net live change was zero in every measured batch for **both** versions.
The counters cover Rust allocations on the measuring thread. They exclude
stack space, OS handles, driver allocations and OS-internal memory.

| Case | Allocations | Initial bytes | Reallocations | Growth bytes | Peak bytes |
|---|---:|---:|---:|---:|---:|
| Poll 32 and all 32-sensor replays | 1 / 0 | 8 / 0 | 3 / 0 | 56 / 0 | 64 / 0 |
| Replay 4 | 1 / 0 | 8 / 0 | 0 / 0 | 0 / 0 | 8 / 0 |
| Replay 16 | 1 / 0 | 8 / 0 | 2 / 0 | 24 / 0 | 32 / 0 |
| Replay 255 | 1 / 0 | 8 / 0 | 6 / 0 | 504 / 0 | 512 / 0 |
| Connect replay 32 | 3 / 2 | 24 / 128 | 11 / 0 | 360 / 0 | 384 / 128 |
| Raw transport and Linux heartbeat | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| Windows discovery, cold and warm | 15 / 4 | 1004 / 548 | 8 / 0 | 366 / 0 | 636 / 548 |
| Linux discovery | 358 / 169 | 5717 / 991 | 174 / 0 | 3142 / 0 | 236 / 131 |
| Linux open, clear and close | 4 / 0 | 84 / 0 | 0 / 0 | 0 / 0 | 68 / 0 |

Connection now allocates space for both arrays at their final lengths.
A fragmented reply can still grow the line buffer when it first exceeds
previously observed fragment sizes. The warm polling results cover the
tested reply patterns, excluding the worker's UI updates and sleeps.

## Reproduction

Run from the repository root with the baseline commit and its crates available
locally. The [runner](../../tools/serial-reference/run.py) creates an isolated
workspace under `target/serial-reference`. The old dependency exists only in
that comparison. Both implementations share a release binary with optimization
level 3, LTO and panic abort. The second build instruments allocations separately.

```powershell
py tools/serial-reference/run.py --pairs 32
py tools/serial-reference/run.py --allocations
```

```sh
CARGO_TARGET_DIR=~/deadsync-serial-reference taskset -c 6 python3 tools/serial-reference/run.py --pairs 32
CARGO_TARGET_DIR=~/deadsync-serial-reference taskset -c 6 python3 tools/serial-reference/run.py --allocations
```

The CSV reports batch totals. Divide by `n` except for live delta and peak.
The runner compares enumerated ports, USB metadata, thresholds and readings.
This run used an Intel Xeon E5-2696 v4, Rust 1.100.0 on Windows and 1.100.1
on Linux. Windows uses `QueryThreadCycleTime`. Linux requires permission
to count user-mode hardware cycles via `perf_event_open` and an available
CPU for `taskset`. Compare cycles within each platform only.

These measurements do not establish physical USB latency, DTR behavior,
unplug and reconnect behavior on real controllers, or performance on macOS
and FreeBSD. See the [hardware validation notes](../teejusb-fsr.md).
