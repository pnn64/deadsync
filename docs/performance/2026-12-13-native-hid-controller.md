# FreeBSD HID controller input, 2026-12-13

The reference is the FreeBSD hidraw backend at `fc8c5bb86` with `hidparser` 1.0.4. The new implementation compiles descriptor items directly into controller fields and reads values from borrowed bytes. It compares short repeated payloads with fixed-size loads. Device discovery, reads, polling and the report routing policy are unchanged.

The FreeBSD x64 normal dependency graph drops from 38 to 37 external packages. The other checked targets keep their previous counts. The reference tool uses a separate Cargo workspace under `target` to build the archived code with the old crate.

## Behavior

Both implementations agreed on 6,204 descriptor cases and 96,930 report comparisons. The comparison covers errors, report IDs and sizes, field types, usages, bit positions, logical bounds, integer values, routing decisions and ordered events with a deterministic clock. Cases include all item headers, truncated descriptors, signed and unsigned widths from 1 to 64 at every bit offset, short reads, duplicate inputs and 4,096 generated sequences. The generator exercises nested collections, mixed IDs, usage ranges, invalid report tails and the original global push/pop behavior.

Two malformed field cases are excluded from differential execution. The original decoder can panic on a signed field of width zero or a field wider than 64 bits. The new decoder skips those values. Unit tests cover them separately. Overflow in descriptor bit offsets stops the affected report at its valid prefix.

## CPU measurements

Debian x86-64 under WSL2, Xeon E5-2696 v4, CPU 6, Rust 1.100.1, release opt-level 3, LTO and panic abort. The same executable runs both code paths. Linux `perf_event_open` measures user-space thread cycles, excluding kernel and hypervisor. These results cover the portable FreeBSD input code. Physical controller I/O and FreeBSD runtime performance remain unmeasured.

Each row gives medians per operation over 96 paired batches after warmup, alternating which implementation runs first. Wins count pairs with fewer cycles. Parse includes route construction and drop (128 operations). Changed reports alternate zero and 0x55 payloads (1,024 operations). Duplicate reports repeat the last payload (8,192 operations). Both include routing, cache handling and any events passed to a black-box consumer.

The seven-byte gamepad has 16 buttons, four axes, a hat and four D-pad bits. Padding extends it to 39 bytes. The six signed 12-bit axes start three bits into their report. Both numbered cases deliver ID 4, the last ID in sorted order.

| Operation | Fixture | Old cycles | New cycles | Change | Old ns | New ns | Wins |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Parse | 8 buttons | 5,582.7 | 991.2 | -82.2% | 2,026.5 | 361.0 | 96/96 |
| Parse | Padded gamepad | 16,367.0 | 2,181.6 | -86.7% | 5,817.7 | 794.5 | 96/96 |
| Parse | Gamepad | 15,457.5 | 2,076.9 | -86.6% | 5,622.8 | 771.2 | 96/96 |
| Parse | 6 signed axes | 5,117.2 | 978.9 | -80.9% | 1,862.2 | 352.4 | 96/96 |
| Parse | 64 buttons | 31,367.8 | 2,830.2 | -91.0% | 11,138.2 | 1,044.1 | 96/96 |
| Parse | 4 IDs, lookup | 66,319.0 | 8,154.9 | -87.7% | 22,020.1 | 2,708.0 | 96/96 |
| Parse | 2 IDs, scan | 31,596.3 | 4,201.2 | -86.7% | 10,643.1 | 1,442.3 | 96/96 |
| Changed | 8 buttons | 711.7 | 219.8 | -69.1% | 252.0 | 77.0 | 96/96 |
| Changed | Padded gamepad | 2,321.4 | 660.4 | -71.6% | 831.8 | 239.4 | 96/96 |
| Changed | Gamepad | 2,320.8 | 662.6 | -71.4% | 831.7 | 240.6 | 96/96 |
| Changed | 6 signed axes | 1,004.3 | 244.6 | -75.6% | 374.0 | 91.1 | 96/96 |
| Changed | 64 buttons | 5,180.8 | 1,471.2 | -71.6% | 1,779.0 | 511.4 | 96/96 |
| Changed | 4 IDs, lookup | 2,347.6 | 671.3 | -71.4% | 747.1 | 223.8 | 96/96 |
| Changed | 2 IDs, scan | 2,330.9 | 654.9 | -71.9% | 758.7 | 231.9 | 96/96 |
| Duplicate | 8 buttons | 27.1 | 18.2 | -33.0% | 9.6 | 6.5 | 96/96 |
| Duplicate | Padded gamepad | 30.3 | 28.1 | -7.3% | 11.3 | 10.5 | 96/96 |
| Duplicate | Gamepad | 30.1 | 20.7 | -31.3% | 10.9 | 7.6 | 96/96 |
| Duplicate | 6 signed axes | 30.1 | 21.2 | -29.7% | 11.0 | 7.8 | 96/96 |
| Duplicate | 64 buttons | 30.1 | 21.1 | -29.8% | 10.3 | 7.3 | 96/96 |
| Duplicate | 4 IDs, lookup | 35.1 | 25.7 | -26.8% | 11.4 | 8.5 | 95/96 |
| Duplicate | 2 IDs, scan | 35.1 | 23.2 | -34.1% | 11.6 | 7.7 | 96/96 |

## Rust allocations

A separate instrumented build counts 128 parses and 1,000 operations per report case after warmup. The first five numeric columns show old to new values per parse. Bytes count fresh allocation requests. Growth sums positive size changes on reallocation. Peak is the maximum live byte count during the batch. All batches ended with zero net live bytes.

| Fixture | Allocations | Bytes | Reallocations | Growth (B) | Peak (B) | Old changed report calls / bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 8 buttons | 29 -> 5 | 3,961 -> 833 | 2 -> 0 | 1,056 -> 0 | 3,297 -> 833 | 8 / 8 |
| Padded gamepad | 72 -> 5 | 5,955 -> 1,255 | 7 -> 1 | 8,320 -> 768 | 11,303 -> 2,023 | 25 / 25 |
| Gamepad | 72 -> 5 | 5,923 -> 1,223 | 6 -> 1 | 7,392 -> 768 | 11,271 -> 1,991 | 25 / 25 |
| 6 signed axes | 26 -> 5 | 3,826 -> 746 | 2 -> 0 | 1,056 -> 0 | 3,144 -> 746 | 6 / 12 |
| 64 buttons | 141 -> 5 | 9,344 -> 3,528 | 8 -> 0 | 15,840 -> 0 | 23,464 -> 3,528 | 64 / 64 |
| 4 IDs, lookup | 273 -> 11 | 20,536 -> 3,548 | 24 -> 4 | 29,568 -> 3,072 | 43,836 -> 6,620 | 25 / 25 |
| 2 IDs, scan | 139 -> 7 | 10,794 -> 1,998 | 12 -> 2 | 14,784 -> 1,536 | 22,126 -> 3,534 | 25 / 25 |

Every changed report now uses zero allocations, bytes and reallocations. Both implementations have zero reallocation growth on changed reports. Duplicate reports use zero allocations and zero growth in both implementations.

## Reproduce

Run from the repository root with the reference commit available and the original dependency cached. Select an available CPU and allow hardware cycle counting. The timing CSV contains case, pair, operations, old and new cycles, then old and new elapsed nanoseconds. Allocation CSV rows contain case, side, operations, calls, bytes, reallocations, growth, net live bytes and peak bytes. Both outputs give batch totals.

```sh
python3 tools/hidparser-reference/build.py
bin="${CARGO_TARGET_DIR:-target/hidparser-reference-posix/target}/release/hidparser-reference"
"$bin" verify
taskset -c 6 "$bin" 96
python3 tools/hidparser-reference/build.py --allocations
"$bin" 1
cargo test --locked --offline -p deadlib-input-native
cargo check --locked --offline -p deadlib-input-native --target x86_64-unknown-freebsd --all-targets
```
