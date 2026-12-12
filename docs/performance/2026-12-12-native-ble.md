# Native Bluetooth Low Energy

Compared with `44f7abb05` using `btleplug` 0.13.5, the new `deadlib-ble`
worker used fewer cycles in all 32 paired batches for every synthetic case.
One notification with two selected devices took 63.7% fewer thread cycles on
Windows and 56.0% fewer user-mode cycles on Linux. Windows adapter enumeration
on a machine with no radio was effectively tied. Its medians were 0.1% higher
for cycles and 0.3% higher for elapsed time, with mixed paired results.

The crate has zero Cargo dependencies on every target. Windows uses WinRT,
Linux talks to BlueZ via the system libdbus, and macOS uses CoreBluetooth.
Windows 7 and FreeBSD keep the unsupported implementation. The workspace lockfile
went from 532 to 497 packages. Other crates still use Tokio, Futures and UUID.

## Scope of the comparison

- `adapters` queries the real Windows device collection five times per batch.
  The worker retains the WinRT factory and selector and enumerates devices
  again on every retry. The old runtime was initialized before timing.
- `bluez` runs twelve discoveries per batch via real D-Bus IPC to a simulated
  adapter with one device on a private bus. It includes decoding and snapshot
  publication. The new implementation uses a single managed-object reply.
- `first-scan` creates the device table, event queue and initial published
  snapshot from two or sixteen already available records. `scan` replays
  unchanged records through the worker. These cases exclude OS enumeration.
- `live-idle` checks two linked devices. `notification` adds one three-byte
  payload to the pass. `both-players` adds two eight-byte payloads, `burst`
  adds sixteen twenty-byte payloads, and `inline-64` and `long-512` each
  add two payloads of the stated size. These include the worker queue,
  selection and event delivery. OS callbacks, radio latency, worker sleeps
  and heart-rate decoding are outside the replay.

## CPU and elapsed time

Each pair of numbers shows original / native. The measurements are medians
of per-operation batch means after warmup. Order alternated across 32 pairs.
Wins count pairs with lower cycles / lower elapsed time. The machine was a
Xeon E5-2696 v4. Windows x64 used Rust 1.100.0 and `QueryThreadCycleTime`.
Debian x64 under WSL2 used Rust 1.100.1, CPU 6, and `perf_event_open` for
user-space cycles. Compare counts within each operating system only.

### Windows

| Case | Cycles | Change | Elapsed ns | Change | Wins / 32 |
|---|---:|---:|---:|---:|---:|
| adapters | 13,086,700 / 13,099,914 | +0.1% | 6,121,580.0 / 6,139,390.0 | +0.3% | 15 / 14 |
| first-scan-2 | 2,292 / 1,637 | -28.6% | 1,046.4 / 748.9 | -28.4% | 32 / 32 |
| first-scan-16 | 15,512 / 10,787 | -30.5% | 7,096.4 / 4,920.6 | -30.7% | 32 / 32 |
| scan-2 | 1,231 / 229 | -81.4% | 561.5 / 104.5 | -81.4% | 32 / 32 |
| scan-16 | 8,105 / 2,781 | -65.7% | 3,697.8 / 1,269.0 | -65.7% | 32 / 32 |
| live-idle | 554 / 260 | -53.1% | 252.6 / 118.8 | -53.0% | 32 / 32 |
| notification | 906 / 329 | -63.7% | 413.2 / 150.0 | -63.7% | 32 / 32 |
| both-players | 1,181 / 400 | -66.1% | 538.8 / 182.5 | -66.1% | 32 / 32 |
| burst | 5,689 / 1,521 | -73.3% | 2,596.3 / 696.0 | -73.2% | 32 / 32 |
| inline-64 | 1,343 / 456 | -66.1% | 612.9 / 208.0 | -66.1% | 32 / 32 |
| long-512 | 1,283 / 687 | -46.5% | 585.5 / 313.5 | -46.5% | 32 / 32 |

### Linux

| Case | Cycles | Change | Elapsed ns | Change | Wins / 32 |
|---|---:|---:|---:|---:|---:|
| bluez | 368,386 / 146,668 | -60.2% | 527,516.6 / 261,742.2 | -50.4% | 32 / 32 |
| first-scan-2 | 1,899 / 1,185 | -37.6% | 640.6 / 409.4 | -36.1% | 32 / 32 |
| first-scan-16 | 18,005 / 10,437 | -42.0% | 5,860.3 / 3,469.0 | -40.8% | 32 / 31 |
| scan-2 | 1,093 / 311 | -71.5% | 347.5 / 103.6 | -70.2% | 32 / 32 |
| scan-16 | 6,245 / 2,752 | -55.9% | 1,969.4 / 874.6 | -55.6% | 32 / 32 |
| live-idle | 710 / 330 | -53.5% | 255.6 / 117.3 | -54.1% | 32 / 32 |
| notification | 1,019 / 448 | -56.0% | 343.9 / 153.5 | -55.4% | 32 / 32 |
| both-players | 1,344 / 564 | -58.0% | 500.3 / 208.4 | -58.3% | 32 / 32 |
| burst | 6,044 / 2,260 | -62.6% | 2,227.2 / 844.1 | -62.1% | 32 / 32 |
| inline-64 | 1,343 / 572 | -57.4% | 487.9 / 208.0 | -57.4% | 32 / 32 |
| long-512 | 1,387 / 652 | -53.0% | 463.0 / 217.5 | -53.0% | 32 / 32 |

## Rust heap

A separate run counts successful allocation calls, initial bytes requested,
reallocations and positive reallocation growth per operation. Live delta and
peak additional live bytes are for the whole batch. Synthetic cases gave
the same counts on both platforms. Counters only see Rust heap operations
on the calling thread. OS allocations and frees on other threads are excluded.
A nonzero batch delta can reflect retained queue capacity or cross-thread
destruction. It does not by itself establish a leak.

| Case | Allocations | Initial bytes | Reallocations | Growth bytes | Live delta B | Peak B |
|---|---:|---:|---:|---:|---:|---:|
| adapters | 4 / 3 | 218 / 130 | 0 / 0 | 0 / 0 | 120 / 0 | 288 / 104 |
| first-scan-2 | 12 / 11 | 2580 / 2000 | 0 / 0 | 0 / 0 | 0 / 0 | 2580 / 2000 |
| first-scan-16 | 71 / 67 | 6620 / 3248 | 0 / 0 | 0 / 0 | 0 / 0 | 5200 / 3248 |
| scan-2 | 4 / 0 | 48 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 24 / 0 |
| scan-16 | 32 / 0 | 384 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 24 / 0 |
| live-idle | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| notification | 1.001 / 0 | 4.568 / 0 | 0 / 0 | 0 / 0 | 1568 / 0 | 1571 / 0 |
| both-players | 2.001 / 0 | 17.568 / 0 | 0 / 0 | 0 / 0 | 1568 / 0 | 1584 / 0 |
| burst | 16 / 0 | 320 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 320 / 0 |
| inline-64 | 2.001 / 0 | 129.568 / 0 | 0 / 0 | 0 / 0 | 1568 / 0 | 1696 / 0 |
| long-512 | 2.001 / 2 | 1025.568 / 1024 | 0 / 0 | 0 / 0 | 1568 / 0 | 2592 / 1024 |
| bluez | 168 / 0 | 12399 / 0 | 9 / 0 | 145 / 0 | 0 / 0 | 6556 / 0 |

The discovery table initially reserves sixteen entries on the first sighting.
This removed two reallocations and 1,248 bytes of growth observed in the
sixteen-device trial. The two-device first scan now uses 2,000 peak bytes,
up from 752 in the initial native version and below the original 2,580.
The table can still grow with more devices. Event buffers grow on the first
burst of a new size and are reused. Notifications up to 64 bytes stay inline.
Larger values are copied in full.

## Behavior checks

The private BlueZ test runs both public monitors against the same fake service.
It checks discovery and the saved BlueZ path, trimmed alias, scan stop before
connection, one shared device for two players, the updated name, the three-byte
notification and disable. It compares event order after coalescing repeated
identical events. The fixture exposed a missing adapter power-on request in
the first version, which was restored before the final comparison.

Native WinRT checks cover adapter enumeration, event handler registration
and removal, advertisement UUID access and buffer lengths. Unit tests cover
priority, retries, stale callbacks, early notifications, payloads up to 512
bytes, sorting and generation changes. The Windows host had no Bluetooth
adapter. Physical connection setup, reconnection, real notification latency
and macOS runtime behavior remain unverified.

## Reproduction

The [runner](../../tools/ble-reference/run.py) creates an isolated project
under `target/ble-reference`. It reads the pinned commit from Git and uses
the local Cargo cache offline. Original and current code share a release
binary with optimization level 3, LTO and panic abort. The allocation build
uses the same accounting as the serial comparison. CSV values are batch totals.
Divide by `n` except for peak and live delta.

```powershell
py tools/ble-reference/run.py --pairs 32
py tools/ble-reference/run.py --allocations
cargo test --locked -p deadlib-ble -p deadsync-heart-rate -- --include-ignored
```

Linux needs permission to count hardware cycles. Choose an available CPU.
The optional private BlueZ fixture also uses `dbus-run-session`, a C compiler
and libsystemd development headers for the simulated service only.

```sh
export CARGO_TARGET_DIR=~/deadsync-ble-reference
taskset -c 6 python3 tools/ble-reference/run.py --pairs 32
taskset -c 6 python3 tools/ble-reference/run.py --allocations
python3 tools/ble-reference/run.py --bluez-test
taskset -c 6 python3 tools/ble-reference/run.py --bluez-bench
taskset -c 6 python3 tools/ble-reference/run.py --bluez-bench --allocations
```
