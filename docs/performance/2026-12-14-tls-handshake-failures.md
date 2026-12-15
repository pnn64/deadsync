# Retrying failed TLS handshakes

The native [connection](../../crates/deadlib-net/src/tls/client/connector.rs) used to report `TLS stream failed` on a retry after a handshake rejection. It now remembers the original error and sends only the unsent part of any alert. If the transport fails on the next poll, that call can return the transport error. Later calls still report the original rejection. Plaintext accepted before the rejection is discarded.

The [handshake reader](../../crates/deadlib-net/src/tls/client/handshake.rs) now distinguishes errors returned by the socket from TLS errors, even when both use `InvalidData`. The client retains the partial record and the key exchange when the socket reports an error or EOF. If the transport returns more bytes on a later call, processing continues without sending a second ClientHello. An ordinary closed TCP connection will continue to return EOF.

## Comparison coverage

The [scripted transport](../../tools/tls-reference/failed.rs) compares 80 sequences of 23 operations against Rustls 0.23.49. All 1,840 observations matched on return value, error kind and text, returned bytes, read and write counts, accepted alert length and flush count. The tests cover fatal peer alerts, incomplete headers, invalid record types and versions, socket resets, interrupted reads, EOF, failed flushes and repeated short, blocked, failed or zero-byte writes. A [native test](../../crates/deadlib-net/src/tls/client/tests.rs) checks the exact seven alert bytes after a buffered write discovers a rejection.

The loopback suite checks wrong-name and unknown-issuer errors across subsequent reads, writes and flushes under TLS 1.2 and 1.3. Release runs used P-256 and RSA certificates. The native-only comparison also exercises [broken pipes during ClientHello](../../tools/tls-reference/checks.rs) and [transport failures inside later handshake records](../../tools/tls-reference/protected_io.rs). The latter inject connection reset, transport InvalidData, EOF, timeout and WouldBlock in succession. Successful cases verify the expected full or resumed handshake and a one-byte round trip.

The native library passed 247 tests on Windows x64. All 241 unit tests also passed when compiled for Windows 7 x64 and executed on the development host. Cargo checked the native DeadSync binary on Windows x64 and the native library on Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64.

## Windows x64 release results

The native client used fewer cycles in 98 of 100 workloads and tied in 2. Both ties were empty reads with buffered plaintext. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

A socket reset immediately after sending ClientHello now saves the interrupted handshake. The open-and-send workload therefore takes four native allocations totaling 15,496 bytes, up from three totaling 7,392 bytes in the [previous native run](2026-12-14-tls-terminal-io.md). The earlier path discarded the state needed for a retry. Rustls used 33 allocations totaling 19,056 bytes. Both the current and previous native runs had zero allocation growth in this case.

The first rejection workload opens the connection and receives a fatal peer alert, with 16 attempts per batch. Three retry workloads time 4,096 calls per batch after an invalid content type. The transport returns `WouldBlock` on further input. These calls check the error kind without formatting the message. The other workloads repeat the [established stream measurements](2026-12-14-tls-terminal-io.md). Duplicate controls are counted once.

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,365,394 | 2,769,816 | -73.35% | 90 / 4 | 26,817.25 / 7,792 | 13.47 / 0 | 3,192.81 / 0 |
| TLS 1.2 resumed | 3,263,170 | 1,501,737 | -53.98% | 69 / 4 | 22,898 / 7,792 | 8.66 / 0 | 2,798.94 / 0 |
| TLS 1.2 64 B | 133,538 | 123,582 | -8.41% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 220,467 | 186,572 | -15.32% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 134,553 | 123,726 | -7.72% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 260,365 | 247,184 | -5.35% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 102.89 | 34.99 | -65.49% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 109.72 | 45.98 | -57.63% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 30.22 | 16.10 | -46.71% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 148,094 | 135,672 | -8.73% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 54.50 | 36.55 | -32.14% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 621 | 536 | -13.77% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 312,674 | 287,641 | -8.00% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 315,703 | 305,266 | -3.52% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 319,410 | 292,288 | -8.43% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 205,088 | 183,972 | -10.05% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 209,365 | 195,163 | -6.41% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 207,376 | 188,005 | -9.78% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read after failure | 460.41 | 218.00 | -51.83% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after failure | 329.71 | 176.33 | -46.33% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after failure | 331.98 | 178.32 | -44.74% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 180,185 | 161,583 | -9.61% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 189,703 | 164,580 | -12.85% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 219,356 | 172,321 | -21.88% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 191,325 | 160,873 | -14.55% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response | 257,576 | 229,645 | -10.81% | 3 / 0 | 32,799 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 pair response | 168,418 | 150,927 | -9.90% | 3 / 0 | 6,031 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 mixed response | 239,433 | 207,626 | -12.75% | 5 / 0 | 24,608 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16385 B | 226,137 | 196,271 | -13.29% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 431,595 | 373,369 | -12.72% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 475,711 | 414,327 | -12.06% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,675,323 | 2,338,718 | -49.82% | 116 / 4 | 31,229 / 8,618 | 8.31 / 0 | 2,797.88 / 0 |
| TLS 1.3 resumed | 2,650,655 | 1,758,524 | -34.41% | 124 / 4 | 30,605 / 8,656 | 14.94 / 0 | 5,590.38 / 0 |
| TLS 1.3 64 B | 135,774 | 125,575 | -7.53% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 225,601 | 191,894 | -14.64% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 140,998 | 128,480 | -8.85% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 292,628 | 278,816 | -4.60% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 106.27 | 35.80 | -66.18% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 113.98 | 47.05 | -58.68% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 31.46 | 16.13 | -48.68% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 145,515 | 132,647 | -10.10% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 54.63 | 36.55 | -31.11% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 657 | 568 | -12.92% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 318,765 | 293,022 | -8.18% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 314,595 | 302,152 | -3.53% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 320,583 | 287,799 | -10.17% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 207,517 | 185,903 | -10.58% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 214,602 | 195,787 | -8.83% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 205,833 | 187,717 | -9.91% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read after failure | 442.56 | 214.46 | -51.64% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after failure | 317.62 | 171.03 | -46.22% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after failure | 316.28 | 174.97 | -44.70% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 182,195 | 162,581 | -10.21% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 187,244 | 162,649 | -12.92% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 212,531 | 170,469 | -19.80% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 188,057 | 161,909 | -13.75% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 263,235 | 217,075 | -17.43% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 full response | 249,067 | 216,866 | -12.44% | 3 / 0 | 32,792 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 pair response | 163,027 | 145,683 | -10.70% | 3 / 0 | 6,024 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 mixed response | 233,431 | 202,365 | -13.64% | 5 / 0 | 24,601 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16385 B | 221,794 | 191,119 | -13.83% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 436,328 | 384,979 | -11.33% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 467,147 | 413,428 | -11.31% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 566,457 | 488,696 | -13.68% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 157,165 | 147,792 | -5.70% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 134,958 | 124,961 | -7.27% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 153,921 | 145,930 | -5.73% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 139,396 | 129,286 | -7.40% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 1,984,098 | 2,757 | -99.86% | 32 / 1 | 14,960 / 1,248 | 7.53 / 0 | 2,787.81 / 0 |
| Open and send | 2,010,181 | 284,650 | -85.85% | 33 / 4 | 19,056 / 15,496 | 7.41 / 0 | 2,769.94 / 0 |
| Open and receive fatal alert | 2,013,755 | 287,888 | -85.87% | 35 / 5 | 19,148 / 7,488 | 7.38 / 0 | 2,767.38 / 0 |
| Handshake read after failure | 436.00 | 207.71 | -52.12% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| Handshake write after failure | 451.27 | 207.90 | -52.89% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| Handshake flush after failure | 443.45 | 211.73 | -52.52% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 flight read | 10,736,567 | 2,727,507 | -74.72% | 90 / 5 | 26,849.06 / 10,080 | 20.59 / 1 | 19,597.38 / 4,096 |
| TLS 1.2 flight send | 10,623,032 | 2,803,564 | -73.57% | 90 / 5 | 26,816.81 / 10,048 | 13.41 / 0 | 3,194.25 / 0 |
| TLS 1.2 first write | 10,711,408 | 2,805,292 | -74.03% | 92 / 7 | 26,929.69 / 15,943 | 15.5 / 0 | 7,295.31 / 0 |
| TLS 1.2 first read | 10,584,510 | 2,812,453 | -73.53% | 90 / 5 | 26,833.19 / 15,912 | 15.53 / 0 | 7,299.19 / 0 |
| TLS 1.2 paused | 10,910,056 | 2,891,007 | -73.57% | 90 / 5 | 26,832.62 / 15,912 | 15.5 / 0 | 7,298.38 / 0 |
| TLS 1.2 send | 11,029,326 | 2,946,596 | -73.33% | 90 / 5 | 26,817.06 / 15,896 | 13.44 / 0 | 3,190.94 / 0 |
| TLS 1.2 renew flight read | 3,596,398 | 1,715,283 | -51.86% | 72 / 5 | 24,138 / 10,240 | 18 / 1 | 23,432.25 / 4,096 |
| TLS 1.2 renew flight send | 3,509,997 | 1,700,137 | -51.46% | 72 / 5 | 24,106 / 10,208 | 9.06 / 0 | 2,957 / 0 |
| TLS 1.3 first write | 4,960,152 | 2,582,994 | -48.79% | 118 / 7 | 31,342.16 / 16,769 | 10.5 / 0 | 6,921.88 / 0 |
| TLS 1.3 first read | 4,849,688 | 2,283,733 | -52.21% | 116 / 5 | 31,245.09 / 16,738 | 10.47 / 0 | 6,898.31 / 0 |
| TLS 1.3 paused | 4,733,298 | 2,199,637 | -53.41% | 116 / 5 | 31,244.94 / 16,738 | 10.47 / 0 | 6,914.38 / 0 |
| TLS 1.3 protected read | 4,875,808 | 2,266,722 | -53.56% | 116 / 5 | 31,261 / 9,882 | 14.38 / 0 | 15,093.81 / 0 |
| TLS 1.3 finished send | 4,771,463 | 2,277,477 | -52.62% | 116 / 5 | 31,228.75 / 9,850 | 8.66 / 0 | 2,845.75 / 0 |
| TLS 1.3 blocked send | 4,762,080 | 2,320,911 | -52.16% | 116 / 5 | 31,228.84 / 9,850 | 8.38 / 0 | 2,814.38 / 0 |
| TLS 1.3 send | 4,786,691 | 2,364,811 | -50.51% | 116 / 5 | 31,228.94 / 16,722 | 8.5 / 0 | 2,812.12 / 0 |
| TLS 1.3 retry send | 4,965,639 | 2,365,579 | -52.29% | 114 / 7 | 30,374.94 / 18,328 | 17.56 / 0 | 3,548.62 / 0 |
| TLS 1.2 bad tag | 10,813,146 | 2,907,991 | -73.12% | 93 / 7 | 26,892.5 / 7,862 | 13.5 / 0 | 3,180.5 / 0 |
| TLS 1.3 bad tag | 4,988,192 | 2,468,140 | -50.20% | 119 / 7 | 31,297.25 / 8,688 | 8.25 / 0 | 2,819 / 0 |
| TLS 1.2 post finished | 11,048,670 | 3,084,661 | -72.00% | 94 / 6 | 26,803.12 / 7,872 | 13.56 / 0 | 3,211.19 / 0 |
| TLS 1.2 post short | 11,044,499 | 3,027,536 | -72.55% | 92 / 6 | 26,798.94 / 7,872 | 13.53 / 0 | 3,205.38 / 0 |
| TLS 1.2 post split | 11,046,146 | 3,048,608 | -72.20% | 94 / 7 | 26,802.81 / 7,924 | 13.47 / 0 | 3,192.5 / 0 |
| TLS 1.3 post finished | 5,134,023 | 2,576,600 | -49.54% | 120 / 6 | 30,939.97 / 8,698 | 8.66 / 0 | 2,822.69 / 0 |
| TLS 1.3 post short | 5,104,472 | 2,612,928 | -49.12% | 118 / 6 | 30,931.94 / 8,698 | 8.47 / 0 | 2,804.88 / 0 |
| TLS 1.3 post split | 5,046,414 | 2,591,911 | -48.49% | 120 / 7 | 30,940 / 8,750 | 8.53 / 0 | 2,807.81 / 0 |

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
