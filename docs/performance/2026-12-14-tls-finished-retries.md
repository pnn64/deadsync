# Retrying Finished after peer authentication

A persistent transport stall exposed 940 differences in 2,025 observations against Rustls 0.23.49. For example, a second explicit flush after a stalled TLS 1.3 Finished tried three writes and two transport flushes in the native client. Rustls tried two writes and one transport flush. Both returned `WriteZero`.

## What changed

Once the peer has authenticated, the [native stream](../../crates/deadlib-net/src/tls/client/stream.rs) owns the unsent client response. The first poll uses the already sealed bytes. A partial write copies only the remaining ciphertext and saves the length of the first incomplete record. Incoming application data can be read while the transport is stalled. Any accepted application writes follow the unsent ciphertext in order.

This applies to [TLS 1.3](../../crates/deadlib-net/src/tls/client/handshake/protected.rs) and [resumed TLS 1.2](../../crates/deadlib-net/src/tls/client/tls12/progress.rs). A full TLS 1.2 handshake still needs the server Finished after sending the client response, so it retains the handshake retry path. A transport error leaves the authenticated stream available for a later operation. The eager connector drains the response before returning.

## Comparison coverage

The [loopback test](../../tools/tls-reference/protected_io/stalled.rs) exercises 75 sequences per handshake type. It stalls after 0, 3, 6, 12 or 48 bytes and starts with a read, empty read, write, empty write or flush. The transport initially returns zero, `BrokenPipe` or `WouldBlock`, then returns zero on every write until the test releases it. Each sequence compares nine operation results and counts stalled writes, flushes and reads. The server echoes the accepted byte sequence to check for omissions, duplicates and reordering.

All 2,025 observations matched in the native-only debug run and in release comparisons using P-256 and RSA certificates. The [unit tests](../../crates/deadlib-net/src/tls/client/tests.rs) check buffered incoming records and every split in a synthetic two-record flight followed by two application records.

The native library passed 251 tests on Windows x64. All 245 unit tests also passed when compiled for Windows 7 x64 and executed on the development host. Cargo checked the native DeadSync binary on Windows x64 and the native library on Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64.

## Windows x64 release results

The native client used fewer cycles in 110 of 112 workloads and tied in 2. Both ties were empty reads with buffered plaintext. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

Compared with the previous native run, the three-zero response workload allocated 8,021 bytes instead of 10,208 for resumed TLS 1.2 and 8,716 instead of 9,850 for TLS 1.3. Both still used five allocations and zero growth.

The three persistent stall workloads stop after byte 12, issue four explicit flushes and write one byte while still stalled. Timing includes connection setup, recovery and a one-byte round trip. The remaining workloads repeat the [zero-byte handshake measurements](2026-12-14-tls-handshake-zero-writes.md). Duplicate controls are counted once. Windows reported a local socket address conflict (10048) during two post-handshake timing runs. Both partial runs were discarded. The table uses the complete rerun with the same executable.

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,720,600 | 2,792,150 | -73.85% | 90 / 4 | 26,821.19 / 7,792 | 13.59 / 0 | 3,208.88 / 0 |
| TLS 1.2 resumed | 3,243,881 | 1,491,174 | -54.23% | 69 / 4 | 22,902 / 7,792 | 8.69 / 0 | 2,810.88 / 0 |
| TLS 1.2 64 B | 140,624 | 128,486 | -8.44% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 229,282 | 196,994 | -13.84% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 138,841 | 127,986 | -8.03% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 254,665 | 241,556 | -4.91% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 96.57 | 33.39 | -65.43% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 106.27 | 43.78 | -58.42% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 31.83 | 14.58 | -52.59% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 143,351 | 129,687 | -9.72% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 54.10 | 34.99 | -34.52% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 616 | 493 | -19.73% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 334,377 | 306,360 | -8.75% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 330,732 | 312,880 | -6.42% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 324,455 | 298,256 | -7.99% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 222,669 | 196,449 | -13.40% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 216,722 | 201,354 | -6.08% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 217,686 | 192,663 | -10.52% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read after failure | 505.18 | 232.28 | -55.00% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after failure | 321.85 | 173.01 | -46.17% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after failure | 341.33 | 176.47 | -46.31% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 188,492 | 172,088 | -9.79% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 195,170 | 173,515 | -11.34% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 213,985 | 171,906 | -19.04% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 197,725 | 170,966 | -14.30% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response | 259,336 | 227,162 | -12.65% | 3 / 0 | 32,799 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 pair response | 169,536 | 147,960 | -13.30% | 3 / 0 | 6,031 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 mixed response | 232,955 | 207,126 | -12.35% | 5 / 0 | 24,608 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16385 B | 236,254 | 202,684 | -14.49% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 444,439 | 396,400 | -10.54% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 480,815 | 428,598 | -11.26% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,751,818 | 2,342,916 | -50.93% | 116 / 4 | 31,235.12 / 8,618 | 8.59 / 0 | 2,835.56 / 0 |
| TLS 1.3 resumed | 2,776,593 | 1,865,914 | -32.30% | 124 / 4 | 30,611 / 8,656 | 14.94 / 0 | 5,606 / 0 |
| TLS 1.3 64 B | 140,010 | 128,188 | -8.38% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 226,510 | 195,503 | -13.73% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 141,622 | 129,323 | -9.29% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 291,969 | 281,571 | -3.95% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 96.00 | 33.39 | -65.21% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 113.58 | 44.43 | -58.41% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 32.61 | 14.58 | -52.80% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 148,499 | 133,919 | -10.25% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 53.29 | 37.30 | -30.86% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 595 | 474 | -19.16% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 332,344 | 300,866 | -8.81% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 336,854 | 316,663 | -6.93% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 323,330 | 290,947 | -10.38% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 218,077 | 193,688 | -11.55% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 224,703 | 208,889 | -6.78% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 219,695 | 196,075 | -10.99% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read after failure | 467.13 | 216.93 | -53.66% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after failure | 322.34 | 171.11 | -46.91% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after failure | 328.12 | 176.44 | -46.25% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 190,505 | 170,003 | -10.64% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 188,839 | 164,916 | -12.57% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 214,736 | 170,795 | -19.97% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 192,481 | 166,446 | -13.30% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 267,046 | 220,272 | -16.75% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 full response | 261,901 | 227,296 | -12.72% | 3 / 0 | 32,792 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 pair response | 169,869 | 150,563 | -11.96% | 3 / 0 | 6,024 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 mixed response | 239,831 | 207,856 | -13.17% | 5 / 0 | 24,601 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16385 B | 235,091 | 195,701 | -16.14% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 437,590 | 372,903 | -14.96% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 473,918 | 404,635 | -14.57% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 559,296 | 488,648 | -13.33% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 162,193 | 155,516 | -4.94% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 142,884 | 131,683 | -7.69% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 161,065 | 151,918 | -4.96% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 140,878 | 130,359 | -7.52% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 2,027,364 | 3,330 | -99.84% | 32 / 1 | 14,960 / 1,248 | 7.53 / 0 | 2,775.44 / 0 |
| Open and send | 1,989,514 | 288,797 | -85.56% | 33 / 4 | 19,056 / 15,496 | 7.56 / 0 | 2,790.88 / 0 |
| Open and receive fatal alert | 1,983,711 | 285,432 | -85.75% | 35 / 5 | 19,148 / 7,488 | 7.56 / 0 | 2,786.88 / 0 |
| Handshake read after failure | 464.19 | 206.13 | -55.72% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| Handshake write after failure | 417.14 | 207.12 | -50.48% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| Handshake flush after failure | 415.80 | 230.65 | -44.63% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response, persistent stall | 10,981,475 | 3,006,546 | -72.39% | 92 / 7 | 26,941.69 / 10,095 | 13.59 / 0 | 3,216.56 / 0 |
| TLS 1.2 full response, three zeros | 11,069,193 | 3,105,212 | -72.01% | 90 / 5 | 26,820.81 / 10,048 | 13.41 / 0 | 3,191.69 / 0 |
| TLS 1.2 flight read | 11,232,062 | 3,064,439 | -72.69% | 90 / 5 | 26,852.94 / 10,080 | 20.38 / 1 | 19,564.19 / 4,096 |
| TLS 1.2 flight send | 11,085,518 | 3,095,471 | -72.32% | 90 / 5 | 26,821.06 / 10,048 | 13.5 / 0 | 3,202.25 / 0 |
| TLS 1.2 first write | 11,086,286 | 3,042,297 | -72.50% | 92 / 7 | 26,934 / 15,943 | 15.62 / 0 | 7,308.19 / 0 |
| TLS 1.2 first read | 10,793,584 | 2,994,227 | -72.65% | 90 / 5 | 26,837.31 / 15,912 | 15.47 / 0 | 7,285.62 / 0 |
| TLS 1.2 paused | 10,876,554 | 2,978,834 | -72.63% | 90 / 5 | 26,836.81 / 15,912 | 15.5 / 0 | 7,287.19 / 0 |
| TLS 1.2 ClientHello, one zero | 10,834,932 | 3,032,502 | -71.98% | 90 / 4 | 26,821.38 / 7,792 | 13.53 / 0 | 3,200.31 / 0 |
| TLS 1.2 ClientHello, three zeros | 10,930,085 | 3,062,958 | -72.18% | 90 / 5 | 26,820.75 / 15,896 | 13.5 / 0 | 3,193.69 / 0 |
| TLS 1.2 send | 11,303,399 | 3,104,444 | -72.42% | 90 / 5 | 26,820.81 / 15,896 | 13.53 / 0 | 3,204.56 / 0 |
| TLS 1.2 resumed response, persistent stall | 3,701,950 | 1,907,674 | -48.37% | 72 / 5 | 24,134 / 8,037 | 9.22 / 0 | 2,996.25 / 0 |
| TLS 1.2 resumed response, three zeros | 3,825,364 | 1,827,090 | -51.42% | 72 / 5 | 24,110 / 8,021 | 9.09 / 0 | 2,973.94 / 0 |
| TLS 1.2 renew flight read | 3,832,799 | 1,946,883 | -48.96% | 72 / 5 | 24,142 / 10,240 | 18.03 / 1 | 23,422 / 4,096 |
| TLS 1.2 renew flight send | 3,785,388 | 1,911,955 | -49.43% | 72 / 6 | 24,110 / 9,269 | 9.12 / 0 | 2,976.62 / 0 |
| TLS 1.3 Finished, persistent stall | 5,268,165 | 2,848,835 | -46.23% | 116 / 5 | 31,258.91 / 8,732 | 8.47 / 0 | 2,817.94 / 0 |
| TLS 1.3 Finished, three zeros | 5,182,587 | 2,841,318 | -44.99% | 116 / 5 | 31,234.94 / 8,716 | 8.59 / 0 | 2,835 / 0 |
| TLS 1.3 first write | 5,182,450 | 2,797,417 | -46.53% | 118 / 7 | 31,347.97 / 16,769 | 10.47 / 0 | 6,925.94 / 0 |
| TLS 1.3 first read | 5,152,516 | 2,897,619 | -44.30% | 116 / 5 | 31,250.88 / 16,738 | 10.66 / 0 | 6,937.62 / 0 |
| TLS 1.3 paused | 5,060,353 | 2,851,305 | -44.04% | 116 / 5 | 31,251.19 / 16,738 | 10.59 / 0 | 6,922 / 0 |
| TLS 1.3 protected read | 5,299,142 | 2,963,716 | -45.31% | 116 / 5 | 31,266.91 / 9,530 | 14.47 / 0 | 15,111.88 / 0 |
| TLS 1.3 finished send | 4,822,086 | 2,337,483 | -51.51% | 116 / 6 | 31,234.97 / 9,964 | 8.47 / 0 | 2,834.19 / 0 |
| TLS 1.3 blocked send | 4,862,007 | 2,476,481 | -49.56% | 116 / 5 | 31,234.94 / 8,716 | 8.66 / 0 | 2,850.88 / 0 |
| TLS 1.3 ClientHello, one zero | 4,932,988 | 2,539,313 | -48.54% | 116 / 4 | 31,235.12 / 8,618 | 8.41 / 0 | 2,811.94 / 0 |
| TLS 1.3 ClientHello, three zeros | 5,008,524 | 2,635,894 | -48.75% | 116 / 5 | 31,234.88 / 16,722 | 8.56 / 0 | 2,832.12 / 0 |
| TLS 1.3 send | 5,104,308 | 2,731,540 | -46.82% | 116 / 5 | 31,234.91 / 16,722 | 8.34 / 0 | 2,808.31 / 0 |
| TLS 1.3 second ClientHello, one zero | 5,341,587 | 2,616,193 | -50.78% | 114 / 6 | 30,376.88 / 10,224 | 17.53 / 0 | 3,547.88 / 0 |
| TLS 1.3 second ClientHello, three zeros | 5,308,169 | 2,649,585 | -49.98% | 114 / 7 | 30,376.75 / 18,328 | 17.66 / 0 | 3,560.38 / 0 |
| TLS 1.3 retry send | 5,320,104 | 2,710,386 | -48.58% | 114 / 7 | 30,376.97 / 18,328 | 17.56 / 0 | 3,538.94 / 0 |
| TLS 1.2 bad tag | 11,334,733 | 3,365,374 | -70.21% | 93 / 7 | 26,895.5 / 7,862 | 13.5 / 0 | 3,223 / 0 |
| TLS 1.3 bad tag | 5,039,528 | 2,574,844 | -48.98% | 119 / 7 | 31,303.5 / 8,688 | 8.5 / 0 | 2,806 / 0 |
| TLS 1.2 post finished | 11,080,937 | 3,101,562 | -71.87% | 94 / 6 | 26,807.62 / 7,872 | 13.5 / 0 | 3,196.12 / 0 |
| TLS 1.2 post short | 11,097,975 | 3,129,658 | -71.71% | 92 / 6 | 26,803 / 7,872 | 13.62 / 0 | 3,211.44 / 0 |
| TLS 1.2 post split | 11,111,968 | 3,201,463 | -71.09% | 94 / 7 | 26,807.31 / 7,924 | 13.56 / 0 | 3,206.62 / 0 |
| TLS 1.3 post finished | 5,139,785 | 2,657,514 | -47.73% | 120 / 6 | 30,945.97 / 8,698 | 8.53 / 0 | 2,821.38 / 0 |
| TLS 1.3 post short | 5,097,778 | 2,683,634 | -47.72% | 118 / 6 | 30,938.09 / 8,698 | 8.44 / 0 | 2,798.44 / 0 |
| TLS 1.3 post split | 5,064,743 | 2,696,805 | -46.64% | 120 / 7 | 30,946.16 / 8,750 | 8.59 / 0 | 2,812.69 / 0 |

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
