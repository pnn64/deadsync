# Zero-byte writes on established TLS streams

A transport can return `Ok(0)` when the client still has ciphertext to send. In the first failing comparison the application wrote one byte and then attempted a read. Rustls 0.23.49 tried the transport write three times, flushed three times and returned `WouldBlock`. The native client made two attempts, never flushed and returned `WriteZero`. Neither client polled the socket for input.

The [native stream](../../crates/deadlib-net/src/tls/client/stream.rs) now retains the unsent suffix and flushes once per round that ends in a successful zero-byte write. The next operation can retry. If an explicit flush still cannot drain the queue, it returns `WriteZero`. An explicit transport error remains an error. A stalled write alone does not establish read EOF. The [record reader](../../crates/deadlib-net/src/tls/client/wire.rs) remembers a previous read EOF separately.

When writes resumed, the original client also combined two records into a single transport write. Rustls offered two slices, which a transport using the default vectored writer sends in separate calls. The native client now tracks the length of the first unsent record and reads subsequent lengths from the headers in its own sealed buffer. It offers up to 64 records at a time, refilling after a short write. The single-record path uses one stack slice.

## Verification

The [comparison](../../tools/tls-reference/duplex.rs) checks ordinary and empty reads and writes plus explicit flushes. Each operation runs with repeated zero writes, a zero followed by recovery, an explicit `WriteZero` and a flush that fails after a zero write. Two independent byte allowances of 0 or 3 exercise partial records. The test compares return values and transport calls and verifies both directions of the exchange after recovery. A separate exchange queues 130 one-byte records, leaves the first header incomplete and compares the number of slices and length of the first slice on every call.

Both TLS 1.2 and 1.3 passed all 80 new cases and all 130 vectored write checks per fixture. The native-only debug build ran with P-256, P-384, P-521 and Ed25519 peers. The first parallel P-384 debug run timed out at 180 seconds. The isolated rerun passed in 123 seconds. The release comparison used P-256, P-384 and RSA peers.

The [native unit tests](../../crates/deadlib-net/src/tls/client/tests.rs) compare ciphertext with uninterrupted writes at the 64 KiB limit and across multiple batches. They also cover read EOF followed by a transient error and a stalled write. The native-only library passed 241 tests on Windows x64, including 235 unit tests. Those 235 also passed when compiled for Windows 7 x64 and executed on the development host. Cargo checked the full native DeadSync binary on Windows x64. The native library also passed cross-compilation checks for Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64.

## Windows x64 release results

The native client used fewer cycles in 74 of 76 workloads. The 2 ties were empty reads with buffered plaintext. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

The six new workloads used 5.1% to 12.1% fewer cycles and reduced Rust allocations from five to zero per exchange after warmup. Both clients recorded zero reallocation growth in those cases. Each batch times 32 exchanges on established connections. Each exchange includes the first stalled write, a read, write or flush, recovery and peer acknowledgment. The read and write cases keep returning zero until the test restores the transport. The flush case recovers during the explicit flush. Other workloads repeat the [multi-record, application and handshake checks](2026-12-14-tls-coalesced.md).

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,746,610 | 2,788,309 | -73.94% | 90 / 4 | 26,820.81 / 7,760 | 13.28 / 0 | 3,167.81 / 0 |
| TLS 1.2 resumed | 3,379,340 | 1,543,085 | -54.21% | 69 / 4 | 22,902 / 7,760 | 8.41 / 0 | 2,785.56 / 0 |
| TLS 1.2 64 B | 140,686 | 129,797 | -8.09% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 230,276 | 181,115 | -21.02% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 140,216 | 128,802 | -7.91% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 269,145 | 250,432 | -7.42% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 97.53 | 36.55 | -62.54% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 105.95 | 46.14 | -56.43% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 29.90 | 16.08 | -46.15% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 145,817 | 130,465 | -10.54% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 55.41 | 38.91 | -29.70% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 603 | 510 | -15.79% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 330,234 | 297,172 | -10.00% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 327,614 | 319,520 | -1.88% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 319,853 | 291,928 | -8.37% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 212,860 | 190,042 | -9.94% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 217,984 | 208,017 | -5.13% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 220,608 | 195,187 | -12.15% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 187,587 | 168,566 | -9.85% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 196,236 | 171,409 | -12.60% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 221,102 | 182,068 | -18.25% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 193,774 | 169,293 | -13.36% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16385 B | 221,956 | 183,804 | -17.33% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 444,193 | 377,482 | -14.59% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 481,483 | 407,838 | -15.04% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,709,647 | 2,294,845 | -51.60% | 116 / 4 | 31,235.09 / 8,586 | 8.59 / 0 | 2,831.94 / 0 |
| TLS 1.3 resumed | 2,700,893 | 1,786,648 | -33.16% | 124 / 4 | 30,611 / 8,624 | 15.06 / 0 | 5,634.25 / 0 |
| TLS 1.3 64 B | 138,529 | 127,454 | -8.29% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 222,789 | 175,634 | -21.74% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 140,151 | 130,225 | -5.68% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 294,000 | 286,314 | -3.78% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 97.26 | 36.55 | -61.82% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 106.53 | 45.98 | -56.52% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 30.06 | 16.08 | -46.47% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 148,718 | 135,524 | -9.31% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 54.26 | 38.88 | -29.76% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 605 | 500 | -16.50% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 324,424 | 300,382 | -7.24% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 325,882 | 320,748 | -2.72% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 328,262 | 300,153 | -8.60% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 217,017 | 199,011 | -8.28% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 226,987 | 209,568 | -6.92% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 215,412 | 194,312 | -9.24% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 196,065 | 171,700 | -12.33% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 199,522 | 171,947 | -13.98% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 228,390 | 178,718 | -21.64% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 199,567 | 172,061 | -13.70% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 270,297 | 226,425 | -17.00% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16385 B | 232,389 | 192,735 | -16.76% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 431,486 | 369,281 | -14.46% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 479,162 | 412,372 | -14.43% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 560,370 | 468,447 | -16.17% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 163,099 | 155,756 | -4.39% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 141,358 | 131,460 | -8.11% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 165,942 | 159,323 | -3.42% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 145,213 | 131,436 | -10.18% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 2,043,847 | 2,881 | -99.86% | 32 / 1 | 14,960 / 1,216 | 7.59 / 0 | 2,793.81 / 0 |
| Open and send | 2,009,262 | 282,431 | -86.00% | 33 / 3 | 19,056 / 7,360 | 7.59 / 0 | 2,788.19 / 0 |
| TLS 1.2 flight read | 10,824,340 | 2,829,328 | -74.02% | 90 / 5 | 26,853.06 / 10,048 | 20.41 / 0 | 19,568.81 / 0 |
| TLS 1.2 flight send | 10,681,912 | 2,876,520 | -73.20% | 90 / 5 | 26,821.5 / 10,016 | 13.41 / 0 | 3,192 / 0 |
| TLS 1.2 first write | 10,914,281 | 2,841,538 | -73.90% | 92 / 7 | 26,934.25 / 15,911 | 15.47 / 0 | 7,289.75 / 0 |
| TLS 1.2 first read | 10,835,946 | 2,855,586 | -73.63% | 90 / 5 | 26,836.69 / 15,880 | 15.44 / 0 | 7,288.25 / 0 |
| TLS 1.2 paused | 10,903,169 | 2,838,245 | -73.97% | 90 / 5 | 26,837.25 / 15,880 | 15.56 / 0 | 7,301 / 0 |
| TLS 1.2 send | 10,839,651 | 2,910,296 | -73.22% | 90 / 5 | 26,821.38 / 15,864 | 13.5 / 0 | 3,198.06 / 0 |
| TLS 1.2 renew flight read | 3,620,405 | 1,654,371 | -53.82% | 72 / 5 | 24,142 / 10,208 | 18 / 0 | 23,435.44 / 0 |
| TLS 1.2 renew flight send | 3,466,810 | 1,638,266 | -52.93% | 72 / 5 | 24,110 / 10,176 | 9.22 / 0 | 2,962.94 / 0 |
| TLS 1.3 first write | 4,887,442 | 2,457,989 | -49.69% | 118 / 7 | 31,347.97 / 16,737 | 10.62 / 0 | 6,934.06 / 0 |
| TLS 1.3 first read | 4,892,189 | 2,522,823 | -48.80% | 116 / 5 | 31,250.88 / 16,706 | 10.5 / 0 | 6,927.06 / 0 |
| TLS 1.3 paused | 4,910,462 | 2,499,803 | -49.94% | 116 / 5 | 31,250.75 / 16,706 | 10.66 / 0 | 6,937.5 / 0 |
| TLS 1.3 protected read | 4,995,848 | 2,528,064 | -49.18% | 116 / 5 | 31,266.94 / 9,850 | 14.66 / 0 | 15,136.31 / 0 |
| TLS 1.3 finished send | 4,957,654 | 2,576,848 | -49.06% | 116 / 5 | 31,234.84 / 9,818 | 8.56 / 0 | 2,834.31 / 0 |
| TLS 1.3 blocked send | 4,982,047 | 2,551,907 | -49.02% | 116 / 5 | 31,235.09 / 9,818 | 8.69 / 0 | 2,846.06 / 0 |
| TLS 1.3 send | 4,944,347 | 2,668,735 | -46.02% | 116 / 5 | 31,235.03 / 16,690 | 8.75 / 0 | 2,857.38 / 0 |
| TLS 1.3 retry send | 5,130,401 | 2,555,639 | -50.37% | 114 / 7 | 30,377 / 18,296 | 17.69 / 0 | 3,559.38 / 0 |

## Scope

Rustls remains the production default. These checks cover established streams and the listed error sequences. They do not establish parity for arbitrary provider settings or every ordering of application data, pending output and shutdown.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
cargo check --locked --offline --bin deadsync --no-default-features --features native-tls --target-dir target/native-tls
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
```
