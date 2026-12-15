# I/O after a terminal TLS error

Rustls 0.23.49 kept the original TLS error when the application retried a write or flush. The native stream returned `TLS stream failed`. When the same socket read contained a valid record followed by a protocol error, Rustls reported the error first and allowed the caller to read the earlier plaintext on subsequent calls. Native TLS lost access to that plaintext.

The [native stream](../../crates/deadlib-net/src/tls/client/stream.rs) now tracks the terminal error separately from buffered plaintext. It returns previously authenticated bytes once and rejects new application writes. A later read with no plaintext left [polls the socket](../../crates/deadlib-net/src/tls/client/wire.rs) without decoding more records. A socket reset takes precedence on that call. An explicit flush reports a transport failure first. Both operations preserve the original TLS error for later calls.

A fatal reply follows any queued data and key update. The first attempt writes once and flushes. A short write retains the unsent suffix. The [error representation](../../crates/deadlib-net/src/tls/client/alert.rs) keeps record errors and common protocol diagnostics without formatting a string on each operation.

## Verification

The [loopback test](../../tools/tls-reference/failed.rs) establishes a TLS connection and then controls the transport. Each sequence starts with a read, an empty read, a write that encounters backpressure, or an empty write. The failing input arrives alone or after an authenticated record. The first output attempt succeeds, sends one byte, returns zero, blocks or fails. The test compares return values, error kinds, messages, the bytes delivered to the caller, transport calls and total bytes written. Each of the 40 sequences has 18 operations. All 720 operations matched on TLS 1.2 and again on TLS 1.3, with P-256 and RSA peers in release mode. The native-only debug build also passed with a P-256 peer.

The [native tests](../../crates/deadlib-net/src/tls/client/tests.rs) check a peer fatal alert between two application records, a partial alert write, a socket reset, a failed flush and repeated record errors. The native library passed 245 tests on Windows x64, including 239 unit tests. Those 239 also passed when compiled for Windows 7 x64 and executed on the development host. Cargo checked the native DeadSync binary on Windows x64 and the native library on Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64.

## Windows x64 release results

The native client used fewer cycles in 94 of 96 workloads. The two ties were empty reads with buffered plaintext. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

The first implementation rebuilt a full alert error for each call. In that run, TLS 1.3 reads, writes and flushes on the failed stream took 1,183, 1,158 and 1,150 median cycles respectively, above the reference. The optimized implementation keeps a function for constructing each fixed diagnostic. Its error message requires no separate heap storage. The table shows the optimized rerun. These repeated calls used 44.9% to 51.1% fewer cycles than Rustls. Each call made one Rust allocation of 40 bytes, compared with two allocations totaling 104 bytes in Rustls. Both had zero growth.

The six new workloads time 4,096 calls per batch after an invalid content type has caused the stream to fail. The transport returns `WouldBlock` on input. Each operation checks the error kind without formatting the message. Separate rejection workloads include connection setup and the original error. The remaining workloads repeat the [response and application measurements](2026-12-14-tls-read-windows.md). Duplicate controls in the rejection runs are counted once using the writes run.

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,658,262 | 2,669,724 | -74.99% | 90 / 4 | 26,822.88 / 7,792 | 13.47 / 0 | 3,194.69 / 0 |
| TLS 1.2 resumed | 3,325,974 | 1,454,764 | -56.26% | 69 / 4 | 22,904 / 7,792 | 8.66 / 0 | 2,801.06 / 0 |
| TLS 1.2 64 B | 141,176 | 128,215 | -9.16% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 227,436 | 195,417 | -14.03% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 138,069 | 126,226 | -7.89% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 259,888 | 244,732 | -6.23% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 106.37 | 33.47 | -68.18% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 111.28 | 42.87 | -61.35% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 33.55 | 15.33 | -54.24% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 145,546 | 131,117 | -9.50% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 55.41 | 33.44 | -38.74% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 580 | 466 | -19.47% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 332,265 | 303,003 | -9.44% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 328,063 | 314,959 | -3.83% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 329,946 | 299,470 | -9.21% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 215,233 | 192,419 | -10.65% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 218,389 | 200,455 | -7.77% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 220,344 | 196,645 | -10.14% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read after failure | 421.96 | 210.77 | -51.14% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after failure | 325.04 | 176.79 | -45.37% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after failure | 318.91 | 174.11 | -45.53% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 182,521 | 165,242 | -9.91% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 190,955 | 165,342 | -13.10% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 220,495 | 171,831 | -21.51% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 191,250 | 165,081 | -13.38% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response | 259,284 | 224,813 | -13.73% | 3 / 0 | 32,799 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 pair response | 167,540 | 148,869 | -10.85% | 3 / 0 | 6,031 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 mixed response | 237,039 | 210,597 | -11.13% | 5 / 0 | 24,608 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16385 B | 229,264 | 194,539 | -14.91% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 432,868 | 392,902 | -9.37% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 483,308 | 421,896 | -12.90% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,709,290 | 2,243,784 | -52.67% | 116 / 4 | 31,237.94 / 8,618 | 8.53 / 0 | 2,833.25 / 0 |
| TLS 1.3 resumed | 2,660,862 | 1,722,307 | -36.19% | 124 / 4 | 30,614 / 8,656 | 14.81 / 0 | 5,586.38 / 0 |
| TLS 1.3 64 B | 136,625 | 126,501 | -7.65% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 225,667 | 195,355 | -14.48% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 137,030 | 126,700 | -7.68% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 293,489 | 283,289 | -3.67% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 106.48 | 32.64 | -69.14% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 112.80 | 42.87 | -61.99% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 30.49 | 15.33 | -49.59% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 151,747 | 136,117 | -9.90% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 56.16 | 33.44 | -38.67% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 628 | 508 | -18.43% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 329,133 | 300,958 | -8.58% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 336,860 | 318,299 | -5.66% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 336,068 | 304,206 | -9.40% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 214,499 | 197,145 | -8.13% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 222,717 | 207,698 | -6.63% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 212,311 | 190,464 | -9.83% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read after failure | 431.10 | 211.43 | -50.00% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after failure | 329.17 | 172.93 | -44.89% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after failure | 324.94 | 175.32 | -45.68% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 181,822 | 165,369 | -9.03% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 191,606 | 168,627 | -12.71% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 220,975 | 173,834 | -21.67% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 200,664 | 174,307 | -13.32% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 266,212 | 222,683 | -15.87% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 full response | 256,201 | 223,437 | -12.59% | 3 / 0 | 32,792 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 pair response | 165,647 | 148,094 | -11.11% | 3 / 0 | 6,024 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 mixed response | 244,818 | 215,199 | -11.67% | 5 / 0 | 24,601 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16385 B | 233,682 | 200,386 | -14.05% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 452,458 | 402,148 | -11.58% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 485,863 | 432,713 | -11.63% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 571,523 | 495,381 | -13.48% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 159,333 | 150,340 | -5.67% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 138,848 | 127,169 | -7.89% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 158,537 | 148,378 | -5.95% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 136,875 | 126,597 | -7.66% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 2,026,733 | 2,764 | -99.87% | 32 / 1 | 14,960 / 1,248 | 7.56 / 0 | 2,776.5 / 0 |
| Open and send | 1,998,095 | 278,491 | -86.12% | 33 / 3 | 19,056 / 7,392 | 7.5 / 0 | 2,776.25 / 0 |
| TLS 1.2 flight read | 10,786,806 | 2,785,702 | -74.04% | 90 / 5 | 26,854.75 / 10,080 | 20.59 / 1 | 19,602 / 4,096 |
| TLS 1.2 flight send | 10,855,894 | 2,837,998 | -73.57% | 90 / 5 | 26,822.62 / 10,048 | 13.53 / 0 | 3,201.94 / 0 |
| TLS 1.2 first write | 10,834,712 | 2,793,083 | -74.19% | 92 / 7 | 26,935.81 / 15,943 | 15.62 / 0 | 7,305.38 / 0 |
| TLS 1.2 first read | 10,849,062 | 2,828,586 | -74.17% | 90 / 5 | 26,838.88 / 15,912 | 15.5 / 0 | 7,296.75 / 0 |
| TLS 1.2 paused | 10,620,096 | 2,815,280 | -73.64% | 90 / 5 | 26,839.31 / 15,912 | 15.59 / 0 | 7,305.88 / 0 |
| TLS 1.2 send | 10,882,344 | 2,849,686 | -73.59% | 90 / 5 | 26,822.81 / 15,896 | 13.5 / 0 | 3,192.69 / 0 |
| TLS 1.2 renew flight read | 3,573,378 | 1,637,882 | -54.43% | 72 / 5 | 24,144 / 10,240 | 18.19 / 1 | 23,448.5 / 4,096 |
| TLS 1.2 renew flight send | 3,538,999 | 1,663,261 | -52.85% | 72 / 5 | 24,112 / 10,208 | 9.16 / 0 | 2,987 / 0 |
| TLS 1.3 first write | 4,741,392 | 2,406,845 | -49.63% | 118 / 7 | 31,350.91 / 16,769 | 10.5 / 0 | 6,928 / 0 |
| TLS 1.3 first read | 4,763,260 | 2,439,660 | -48.99% | 116 / 5 | 31,254.06 / 16,738 | 10.62 / 0 | 6,929.5 / 0 |
| TLS 1.3 paused | 4,726,767 | 2,421,277 | -48.40% | 116 / 5 | 31,254 / 16,738 | 10.53 / 0 | 6,928.5 / 0 |
| TLS 1.3 protected read | 4,823,403 | 2,445,230 | -49.51% | 116 / 5 | 31,270.03 / 9,882 | 14.59 / 0 | 15,120.25 / 0 |
| TLS 1.3 finished send | 4,903,438 | 2,578,494 | -47.88% | 116 / 5 | 31,238.12 / 9,850 | 8.44 / 0 | 2,811.81 / 0 |
| TLS 1.3 blocked send | 4,962,730 | 2,622,120 | -47.69% | 116 / 5 | 31,238.22 / 9,850 | 8.59 / 0 | 2,844.62 / 0 |
| TLS 1.3 send | 4,972,882 | 2,608,099 | -48.21% | 116 / 5 | 31,238 / 16,722 | 8.59 / 0 | 2,834.81 / 0 |
| TLS 1.3 retry send | 5,118,713 | 2,509,790 | -50.82% | 114 / 7 | 30,378.38 / 18,328 | 17.62 / 0 | 3,556 / 0 |
| TLS 1.2 bad tag | 11,049,602 | 3,028,058 | -72.51% | 93 / 7 | 26,897.5 / 7,862 | 13.75 / 0 | 3,226 / 0 |
| TLS 1.3 bad tag | 5,041,009 | 2,567,546 | -49.26% | 119 / 7 | 31,306.25 / 8,688 | 8.5 / 0 | 2,834 / 0 |
| TLS 1.2 post finished | 11,168,681 | 3,169,251 | -71.61% | 94 / 6 | 26,809.12 / 7,872 | 13.62 / 0 | 3,212.94 / 0 |
| TLS 1.2 post short | 11,275,358 | 3,325,316 | -70.33% | 92 / 6 | 26,805.19 / 7,872 | 13.56 / 0 | 3,205.81 / 0 |
| TLS 1.2 post split | 11,029,601 | 3,176,440 | -71.35% | 94 / 7 | 26,808.81 / 7,924 | 13.47 / 0 | 3,202.69 / 0 |
| TLS 1.3 post finished | 5,039,473 | 2,658,117 | -47.72% | 120 / 6 | 30,949.12 / 8,698 | 8.59 / 0 | 2,830.38 / 0 |
| TLS 1.3 post short | 5,243,471 | 2,731,952 | -47.99% | 118 / 6 | 30,941.03 / 8,698 | 8.53 / 0 | 2,810.25 / 0 |
| TLS 1.3 post split | 5,159,403 | 2,701,386 | -47.78% | 120 / 7 | 30,948.91 / 8,750 | 8.66 / 0 | 2,818.88 / 0 |

## Scope

Rustls remains the production default. These comparisons cover established streams and the listed failure sequences. They do not establish parity for arbitrary provider settings or every ordering of application data, pending output and shutdown.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
cargo check --locked --offline --bin deadsync --no-default-features --features native-tls --target-dir target/native-tls
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
py tools/tls-reference/run.py --require-candidate --rejections --pairs 48
py tools/tls-reference/run.py --require-candidate --post --pairs 48
```
