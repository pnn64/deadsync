# Buffered application writes during TLS negotiation

The native client differed from Rustls 0.23.49 in 225 of 810 observations when a write was accepted during a partial ServerHello and output then stalled. Of those differences, 135 occurred in full TLS 1.2, 45 in resumed TLS 1.2 and 45 in full TLS 1.3. The transport accepted the same number of bytes in each observation, but the clients differed in write attempts, flushes, reads and buffer boundaries. For example, a full TLS 1.2 response offered one slice to the transport where Rustls offered three.

## What changed

The [connector](../../crates/deadlib-net/src/tls/client/connector.rs) keeps accepted bytes with the handshake state. It attempts one more round of I/O after accepting plaintext. Once the peer has authenticated, the [stream](../../crates/deadlib-net/src/tls/client/stream.rs) encrypts those bytes in order, clears the plaintext and sends the application records immediately after any remaining handshake records. A short write leaves the unsent ciphertext ready to retry. When there is no queued plaintext, the initial send still uses the stack buffer.

[Full TLS 1.2](../../crates/deadlib-net/src/tls/client/tls12/progress.rs) sends the client response before receiving the server Finished. The [writer](../../crates/deadlib-net/src/tls/client/wire.rs) now offers the handshake record, ChangeCipherSpec and Finished as three slices and advances them across partial writes. Application bytes wait for verification of the server Finished.

## Comparison coverage

The [loopback test](../../tools/tls-reference/pending/flight.rs) splits ServerHello to allow one or two writes before authentication. It then stalls the client response or the first application record after 0, 3 or 12 bytes. The transport initially returns zero, `BrokenPipe` or `WouldBlock`, then zero until released. Each of 54 sequences compares five operation results, the number of reads, writes and flushes while stalled, the bytes accepted by the transport and the number of slices offered. After recovery the server echoes every accepted application byte to check for duplication, omission and reordering.

All 810 observations matched across full and resumed TLS 1.2 and full TLS 1.3 in the native-only debug run and release runs with P-256 and RSA certificates. The [unit tests](../../crates/deadlib-net/src/tls/client/tests.rs) retry a synthetic TLS 1.2 response one byte at a time and verify decryption of two queued application records after a flush failure at every possible split.

The networking crate passed 253 native-only tests, 254 default tests and 254 tests with both backends enabled on Windows x64. All 247 native unit tests compiled for Windows 7 x64 passed on the development host. Cargo checked native DeadSync on Windows x64 and the native library on Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64.

## Windows x64 release results

The native client used fewer cycles in 116 of 118 workloads and tied in 2. Both ties were empty reads with buffered plaintext. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

Across the six new cases the native client used 43.7% to 71.5% fewer cycles and made 7 or 8 Rust allocations per operation, compared with 74 to 118 for Rustls. Native reallocation growth was zero throughout those six cases. Rustls grew by 6,903 to 7,300 bytes per operation.

The six queued write workloads include connection setup, a one-byte application write after three bytes of ServerHello, a stall three bytes into the client response or first application record, recovery and a one-byte reply. The other workloads repeat the [Finished retry measurements](2026-12-14-tls-finished-retries.md). Duplicate controls are counted once. Windows reported a local socket address conflict (10048) during the first rejection timing run. The table uses the complete rerun with the same executable and excludes the partial run.

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 11,446,513 | 3,210,819 | -71.83% | 90 / 4 | 26,823 / 7,792 | 13.53 / 0 | 3,204.19 / 0 |
| TLS 1.2 resumed | 3,752,627 | 1,869,701 | -50.64% | 69 / 4 | 22,904 / 7,792 | 8.69 / 0 | 2,821.31 / 0 |
| TLS 1.2 64 B | 143,148 | 130,452 | -9.27% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 231,267 | 198,305 | -14.01% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 140,905 | 129,385 | -7.66% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 273,367 | 261,455 | -4.50% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 101.02 | 33.44 | -66.87% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 113.47 | 44.43 | -60.62% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 30.22 | 15.35 | -49.20% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 148,492 | 134,259 | -8.24% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 53.11 | 34.99 | -34.14% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 579 | 467 | -18.93% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 321,447 | 295,389 | -7.86% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 322,151 | 311,920 | -4.25% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 323,070 | 295,570 | -8.08% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 209,389 | 187,888 | -10.46% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 214,753 | 204,711 | -5.11% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 220,323 | 202,461 | -8.21% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read after failure | 461.86 | 232.84 | -48.60% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after failure | 327.86 | 175.21 | -44.38% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after failure | 329.76 | 182.55 | -45.22% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 180,964 | 169,221 | -6.78% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 199,049 | 174,667 | -12.11% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 229,268 | 180,326 | -20.98% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 206,244 | 174,081 | -15.80% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response | 259,881 | 230,890 | -10.73% | 3 / 0 | 32,799 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 pair response | 175,329 | 157,721 | -10.22% | 3 / 0 | 6,031 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 mixed response | 248,769 | 214,695 | -13.75% | 5 / 0 | 24,608 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16385 B | 236,467 | 207,091 | -12.69% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 461,049 | 404,298 | -11.87% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 499,850 | 432,120 | -13.06% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 5,229,999 | 2,939,653 | -45.32% | 116 / 4 | 31,238 / 8,618 | 8.44 / 0 | 2,816.44 / 0 |
| TLS 1.3 resumed | 2,894,656 | 2,021,019 | -30.86% | 124 / 4 | 30,614 / 8,656 | 14.88 / 0 | 5,572.88 / 0 |
| TLS 1.3 64 B | 143,097 | 132,513 | -7.31% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 233,387 | 200,109 | -14.15% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 142,174 | 133,044 | -6.50% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 296,719 | 281,138 | -4.77% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 104.63 | 33.44 | -67.94% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 113.69 | 44.48 | -60.89% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 30.71 | 15.33 | -50.04% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 144,969 | 132,077 | -8.30% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 53.05 | 34.99 | -34.11% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 580 | 458 | -20.77% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 319,174 | 292,594 | -7.79% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 322,188 | 305,650 | -5.69% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 330,495 | 289,980 | -12.09% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 216,684 | 180,762 | -15.88% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 228,417 | 206,690 | -9.83% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 225,190 | 195,530 | -12.05% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read after failure | 433.51 | 216.61 | -48.99% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after failure | 318.45 | 175.13 | -43.71% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after failure | 335.79 | 189.52 | -43.30% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 187,522 | 170,517 | -9.36% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 196,106 | 170,630 | -12.80% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 225,512 | 179,791 | -20.02% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 195,454 | 171,371 | -13.26% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 265,434 | 223,115 | -16.19% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 full response | 263,153 | 228,177 | -13.13% | 3 / 0 | 32,792 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 pair response | 170,565 | 151,078 | -11.36% | 3 / 0 | 6,024 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 mixed response | 232,708 | 205,545 | -12.35% | 5 / 0 | 24,601 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16385 B | 226,802 | 197,848 | -12.50% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 455,243 | 390,792 | -14.56% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 498,107 | 440,060 | -11.64% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 587,252 | 503,691 | -14.13% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 160,125 | 150,635 | -6.40% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 140,566 | 129,803 | -8.13% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 160,640 | 150,316 | -6.67% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 135,435 | 128,298 | -5.97% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 2,060,518 | 3,255 | -99.84% | 32 / 1 | 14,960 / 1,248 | 7.59 / 0 | 2,802.38 / 0 |
| Open and send | 2,041,549 | 286,691 | -85.95% | 33 / 4 | 19,056 / 15,496 | 7.59 / 0 | 2,782.25 / 0 |
| Open and receive fatal alert | 2,039,663 | 281,618 | -86.23% | 35 / 5 | 19,148 / 7,488 | 7.44 / 0 | 2,762.25 / 0 |
| Handshake read after failure | 469.89 | 207.58 | -55.89% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| Handshake write after failure | 424.85 | 216.45 | -48.80% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| Handshake flush after failure | 433.99 | 215.08 | -50.60% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 full, queued write, client response | 11,367,466 | 3,272,004 | -71.17% | 92 / 8 | 26,967.81 / 18,231 | 15.5 / 0 | 7,299.88 / 0 |
| TLS 1.2 full, queued write, first application record | 11,463,662 | 3,238,092 | -71.47% | 92 / 7 | 26,967.94 / 15,975 | 15.47 / 0 | 7,290.25 / 0 |
| TLS 1.2 full response, persistent stall | 11,433,646 | 3,248,682 | -71.55% | 92 / 7 | 26,943.81 / 10,095 | 13.47 / 0 | 3,191.94 / 0 |
| TLS 1.2 full response, three zeros | 11,415,043 | 3,248,655 | -72.19% | 90 / 5 | 26,822.5 / 10,048 | 13.66 / 0 | 3,219.5 / 0 |
| TLS 1.2 flight read | 10,758,409 | 2,797,171 | -74.06% | 90 / 5 | 26,854.44 / 10,080 | 20.5 / 1 | 19,583.06 / 4,096 |
| TLS 1.2 flight send | 10,696,921 | 2,880,526 | -73.38% | 90 / 5 | 26,823.19 / 10,048 | 13.62 / 0 | 3,212.19 / 0 |
| TLS 1.2 first write | 10,831,474 | 2,878,633 | -73.56% | 92 / 7 | 26,936.12 / 15,943 | 15.56 / 0 | 7,299.12 / 0 |
| TLS 1.2 first read | 10,824,012 | 2,849,412 | -73.73% | 90 / 5 | 26,838.88 / 15,912 | 15.59 / 0 | 7,312.12 / 0 |
| TLS 1.2 paused | 10,897,352 | 2,875,011 | -73.58% | 90 / 5 | 26,838.75 / 15,912 | 15.53 / 0 | 7,301.62 / 0 |
| TLS 1.2 ClientHello, one zero | 10,810,705 | 2,903,436 | -73.08% | 90 / 4 | 26,823.06 / 7,792 | 13.62 / 0 | 3,210.12 / 0 |
| TLS 1.2 ClientHello, three zeros | 10,896,310 | 2,931,807 | -73.08% | 90 / 5 | 26,822.62 / 15,896 | 13.53 / 0 | 3,193.62 / 0 |
| TLS 1.2 send | 10,960,075 | 2,922,423 | -73.48% | 90 / 5 | 26,822.69 / 15,896 | 13.5 / 0 | 3,201.12 / 0 |
| TLS 1.2 resumed, queued write, client response | 3,537,819 | 1,653,576 | -52.72% | 74 / 7 | 24,257 / 16,186 | 11.03 / 0 | 7,034.06 / 0 |
| TLS 1.2 resumed, queued write, first application record | 3,421,429 | 1,610,279 | -52.82% | 74 / 7 | 24,257 / 16,186 | 11.12 / 0 | 7,085.38 / 0 |
| TLS 1.2 resumed response, persistent stall | 3,502,342 | 1,642,326 | -52.89% | 72 / 5 | 24,136 / 8,037 | 9 / 0 | 2,910.69 / 0 |
| TLS 1.2 resumed response, three zeros | 3,544,541 | 1,704,336 | -52.04% | 72 / 5 | 24,112 / 8,021 | 8.91 / 0 | 2,938.38 / 0 |
| TLS 1.2 renew flight read | 3,715,806 | 1,820,012 | -52.20% | 72 / 5 | 24,144 / 10,240 | 18.03 / 1 | 23,436.94 / 4,096 |
| TLS 1.2 renew flight send | 3,689,631 | 1,809,531 | -51.71% | 72 / 6 | 24,112 / 9,269 | 8.84 / 0 | 2,922.69 / 0 |
| TLS 1.3 full, queued write, client response | 5,155,286 | 2,780,379 | -46.57% | 118 / 7 | 31,383.16 / 16,881 | 10.34 / 0 | 6,902.5 / 0 |
| TLS 1.3 full, queued write, first application record | 5,279,743 | 3,024,381 | -43.72% | 118 / 7 | 31,383.25 / 16,881 | 10.5 / 0 | 6,925 / 0 |
| TLS 1.3 Finished, persistent stall | 5,271,567 | 3,129,850 | -41.35% | 116 / 5 | 31,262.12 / 8,732 | 8.59 / 0 | 2,839.5 / 0 |
| TLS 1.3 Finished, three zeros | 5,327,155 | 3,201,901 | -40.33% | 116 / 5 | 31,237.97 / 8,716 | 8.53 / 0 | 2,822.19 / 0 |
| TLS 1.3 first write | 5,337,554 | 3,058,184 | -43.12% | 118 / 7 | 31,351.03 / 16,849 | 10.56 / 0 | 6,925.38 / 0 |
| TLS 1.3 first read | 4,709,894 | 2,226,718 | -52.88% | 116 / 5 | 31,254.16 / 16,738 | 10.72 / 0 | 6,940.44 / 0 |
| TLS 1.3 paused | 4,735,712 | 2,284,610 | -51.62% | 116 / 5 | 31,253.84 / 16,738 | 10.56 / 0 | 6,933.06 / 0 |
| TLS 1.3 protected read | 4,950,494 | 2,407,311 | -51.23% | 116 / 5 | 31,269.97 / 9,530 | 14.41 / 0 | 15,104.75 / 0 |
| TLS 1.3 finished send | 4,928,324 | 2,470,555 | -49.83% | 116 / 6 | 31,238.12 / 9,964 | 8.69 / 0 | 2,840.38 / 0 |
| TLS 1.3 blocked send | 4,851,828 | 2,541,728 | -48.16% | 116 / 5 | 31,238.03 / 8,716 | 8.53 / 0 | 2,833.56 / 0 |
| TLS 1.3 ClientHello, one zero | 5,147,906 | 2,766,962 | -45.59% | 116 / 4 | 31,238.22 / 8,618 | 8.5 / 0 | 2,819.69 / 0 |
| TLS 1.3 ClientHello, three zeros | 5,423,297 | 3,177,894 | -41.82% | 116 / 5 | 31,238 / 16,722 | 8.53 / 0 | 2,830.62 / 0 |
| TLS 1.3 send | 4,974,226 | 2,340,446 | -51.45% | 116 / 5 | 31,238 / 16,722 | 8.59 / 0 | 2,845.12 / 0 |
| TLS 1.3 second ClientHello, one zero | 5,133,666 | 2,438,810 | -52.79% | 114 / 6 | 30,377.97 / 10,224 | 17.56 / 0 | 3,538.31 / 0 |
| TLS 1.3 second ClientHello, three zeros | 5,658,409 | 2,844,144 | -50.04% | 114 / 7 | 30,378 / 18,328 | 17.62 / 0 | 3,552.94 / 0 |
| TLS 1.3 retry send | 4,965,996 | 2,351,257 | -52.28% | 114 / 7 | 30,378.19 / 18,328 | 17.47 / 0 | 3,527.44 / 0 |
| TLS 1.2 bad tag | 11,362,115 | 3,351,545 | -70.53% | 93 / 7 | 26,897 / 7,862 | 13.25 / 0 | 3,162 / 0 |
| TLS 1.3 bad tag | 4,803,510 | 2,376,197 | -50.42% | 119 / 7 | 31,305.5 / 8,688 | 8.75 / 0 | 2,881.5 / 0 |
| TLS 1.2 post finished | 11,186,626 | 3,144,557 | -71.70% | 94 / 6 | 26,808.88 / 7,872 | 13.47 / 0 | 3,197.88 / 0 |
| TLS 1.2 post short | 11,177,351 | 3,162,556 | -71.54% | 92 / 6 | 26,804.75 / 7,872 | 13.5 / 0 | 3,206.62 / 0 |
| TLS 1.2 post split | 11,244,135 | 3,248,765 | -71.17% | 94 / 7 | 26,809.25 / 7,924 | 13.56 / 0 | 3,215.44 / 0 |
| TLS 1.3 post finished | 5,090,040 | 2,606,069 | -48.52% | 120 / 6 | 30,948.91 / 8,698 | 8.56 / 0 | 2,816.88 / 0 |
| TLS 1.3 post short | 5,312,970 | 2,788,117 | -47.78% | 118 / 6 | 30,941.09 / 8,698 | 8.53 / 0 | 2,807.5 / 0 |
| TLS 1.3 post split | 5,304,958 | 2,792,369 | -47.11% | 120 / 7 | 30,949.09 / 8,750 | 8.38 / 0 | 2,784.19 / 0 |

## Scope

Rustls remains the production default. These comparisons cover the listed negotiation failures and established streams. They do not establish parity for arbitrary provider settings or every ordering of application data, pending output and shutdown.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
cargo check --locked --offline --bin deadsync --no-default-features --features native-tls --target-dir target/native-tls
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
py tools/tls-reference/run.py --require-candidate --rejections --pairs 48
py tools/tls-reference/run.py --require-candidate --post --pairs 48
```
