# Zero-byte writes during TLS negotiation

The native [handshake writer](../../crates/deadlib-net/src/tls/client/wire.rs) previously returned `WriteZero` immediately when the transport accepted zero bytes. In the first comparison, Rustls 0.23.49 flushed the socket, sent the same ClientHello on its second attempt and returned the subsequent read's `WouldBlock`. The native client now retains the exact position in each outbound handshake flight. The same mechanism covers a second ClientHello, the TLS 1.2 client response and the TLS 1.3 Finished.

## Behavior

- An ordinary read or write can poll twice before returning control to the caller. A zero-byte write ends one poll with a transport flush. An explicit `Err(WriteZero)` is still an error.
- While ClientHello is pending after two stalls, a nonempty read returns `WouldBlock` and an empty read returns zero. An application write can buffer plaintext and attempt one more poll. The plaintext waits for authentication.
- An explicit flush can continue draining the unsent bytes. An interrupted drain retries. Another zero during the drain returns `WriteZero`. A successful drain finishes the flush without waiting for a peer reply.
- A failed flush leaves accepted bytes consumed. Retrying preserves the [TLS 1.2](../../crates/deadlib-net/src/tls/client/tls12/progress.rs) and [TLS 1.3](../../crates/deadlib-net/src/tls/client/handshake/protected.rs) response ciphertext.

## Comparison coverage

The [scripted ClientHello tests](../../tools/tls-reference/failed.rs) compare 625 sequences of five operations. All 3,125 observations matched on return value, error kind and message, received bytes, accepted byte count and transport call counts. Each client must retry its own unsent suffix exactly. Offsets include the start of the record, a partial header and the body. Mixed cases introduce interruptions, short writes, `WouldBlock` and an explicit `WriteZero`.

The [loopback checks](../../tools/tls-reference/checks.rs) cover 54 initial ClientHello cases per protocol, 57 second ClientHello cases and 15 buffered application write cases. The last group accepts two distinct bytes during the stall and checks their position before a third byte. The [later handshake tests](../../tools/tls-reference/protected_io.rs) cover 96 write cases for full and resumed TLS 1.2 and 48 for TLS 1.3. The tests confirm the handshake kind and application round trip. The [unit tests](../../crates/deadlib-net/src/tls/client/tests.rs) also compare bytes across multiple record boundaries, exercise a failed transport flush and check the Finished ciphertext cursor.

The release suite passed with P-256 and RSA certificates in separate runs. Concurrent runs after the benchmarks hit a local socket address conflict on Windows (error 10048). A concurrent debug run timed out. The isolated native-only debug run passed. The native library passed 250 tests on Windows x64. All 244 unit tests also passed when compiled for Windows 7 x64 and executed on the development host. Cargo checked the native DeadSync binary on Windows x64 and the native library on Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64.

## Windows x64 release results

The native client used fewer cycles in 107 of 109 workloads and tied in 2. Both ties were empty reads with buffered plaintext. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

Across the nine new workloads, the native client used 46.1% to 73.5% fewer cycles and made four to seven Rust allocations per operation. Rustls made 72 to 116. Native reallocation count and growth were both zero. A third consecutive zero during ClientHello requires the native client to retain the handshake across calls. This costs one additional 8,104-byte allocation compared with recovering from a single zero in the same call.

The nine new workloads stop after byte 12 and return zero once or three times during ClientHello, or three times during a later client flight. They include connection setup and a one-byte round trip. The other workloads repeat the [handshake failure and application measurements](2026-12-14-tls-handshake-failures.md). Duplicate controls are counted once.

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,582,424 | 2,782,985 | -73.86% | 90 / 4 | 26,820.88 / 7,792 | 13.59 / 0 | 3,214 / 0 |
| TLS 1.2 resumed | 3,416,023 | 1,530,025 | -55.32% | 69 / 4 | 22,902 / 7,792 | 8.5 / 0 | 2,785.12 / 0 |
| TLS 1.2 64 B | 136,992 | 126,761 | -7.33% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 224,319 | 192,231 | -14.01% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 137,496 | 126,514 | -7.29% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 265,736 | 251,887 | -6.30% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 98.17 | 34.19 | -65.08% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 115.54 | 42.87 | -62.83% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 31.83 | 14.58 | -54.21% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 147,339 | 135,953 | -9.68% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 50.70 | 35.74 | -29.49% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 597 | 489 | -17.32% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 321,616 | 293,166 | -8.65% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 322,473 | 307,262 | -4.09% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 323,838 | 291,115 | -9.79% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 209,105 | 191,034 | -8.80% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 208,851 | 199,440 | -4.96% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 209,842 | 189,442 | -9.57% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read after failure | 451.59 | 233.35 | -47.93% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after failure | 330.51 | 179.52 | -46.05% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after failure | 330.48 | 188.79 | -42.80% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 182,158 | 166,906 | -8.27% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 182,415 | 164,073 | -10.73% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 222,302 | 174,050 | -20.62% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 187,312 | 161,308 | -13.22% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response | 266,795 | 230,526 | -14.18% | 3 / 0 | 32,799 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 pair response | 170,363 | 153,238 | -10.59% | 3 / 0 | 6,031 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 mixed response | 235,095 | 207,839 | -11.63% | 5 / 0 | 24,608 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16385 B | 229,443 | 195,623 | -14.04% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 447,149 | 395,481 | -11.56% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 488,384 | 431,259 | -11.61% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,766,223 | 2,337,949 | -50.95% | 116 / 4 | 31,235.09 / 8,618 | 8.41 / 0 | 2,810.81 / 0 |
| TLS 1.3 resumed | 2,673,153 | 1,778,910 | -33.97% | 124 / 4 | 30,611 / 8,656 | 15.06 / 0 | 5,609.62 / 0 |
| TLS 1.3 64 B | 138,192 | 126,761 | -8.53% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 227,117 | 195,081 | -13.43% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 140,322 | 129,172 | -7.78% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 289,277 | 281,265 | -2.62% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 100.26 | 34.19 | -65.62% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 115.59 | 42.82 | -62.88% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 31.83 | 14.58 | -53.70% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 150,707 | 132,533 | -12.19% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 49.94 | 34.56 | -29.41% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 624 | 531 | -15.74% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 318,368 | 296,013 | -7.05% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 327,984 | 315,603 | -4.02% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 327,463 | 300,389 | -7.92% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 203,158 | 189,487 | -7.57% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 220,182 | 203,041 | -7.89% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 210,120 | 192,155 | -8.15% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read after failure | 449.85 | 224.35 | -49.28% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after failure | 337.05 | 176.82 | -47.26% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after failure | 344.17 | 183.54 | -45.55% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 185,625 | 164,340 | -11.26% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 190,663 | 167,719 | -13.45% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 216,873 | 175,127 | -19.70% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 189,751 | 167,064 | -12.03% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 258,026 | 217,566 | -15.69% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 full response | 254,956 | 227,690 | -10.52% | 3 / 0 | 32,792 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 pair response | 169,728 | 150,704 | -11.92% | 3 / 0 | 6,024 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 mixed response | 238,651 | 209,002 | -11.95% | 5 / 0 | 24,601 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16385 B | 229,117 | 198,106 | -13.15% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 434,572 | 389,949 | -10.30% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 476,843 | 428,924 | -9.76% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 571,547 | 490,565 | -13.75% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 162,571 | 153,990 | -5.28% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 139,523 | 130,102 | -7.77% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 158,925 | 150,488 | -5.65% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 139,163 | 127,938 | -7.09% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 2,028,382 | 3,231 | -99.84% | 32 / 1 | 14,960 / 1,248 | 7.56 / 0 | 2,782.38 / 0 |
| Open and send | 2,006,240 | 288,814 | -85.75% | 33 / 4 | 19,056 / 15,496 | 7.53 / 0 | 2,783.75 / 0 |
| Open and receive fatal alert | 2,037,358 | 282,400 | -86.10% | 35 / 5 | 19,148 / 7,488 | 7.69 / 0 | 2,809.62 / 0 |
| Handshake read after failure | 423.30 | 209.18 | -49.31% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| Handshake write after failure | 418.40 | 206.32 | -50.60% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| Handshake flush after failure | 418.05 | 210.39 | -49.29% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response, three zeros | 10,909,452 | 2,879,209 | -73.36% | 90 / 5 | 26,820.81 / 10,048 | 13.56 / 0 | 3,198.88 / 0 |
| TLS 1.2 flight read | 10,945,258 | 2,874,380 | -73.83% | 90 / 5 | 26,852.75 / 10,080 | 20.5 / 1 | 19,584.88 / 4,096 |
| TLS 1.2 flight send | 10,939,140 | 2,892,928 | -73.57% | 90 / 5 | 26,821 / 10,048 | 13.53 / 0 | 3,199.94 / 0 |
| TLS 1.2 first write | 10,954,751 | 2,889,278 | -73.66% | 92 / 7 | 26,934.38 / 15,943 | 15.47 / 0 | 7,292.62 / 0 |
| TLS 1.2 first read | 10,915,378 | 2,888,839 | -73.53% | 90 / 5 | 26,837.06 / 15,912 | 15.38 / 0 | 7,284.25 / 0 |
| TLS 1.2 paused | 10,973,272 | 2,925,606 | -73.34% | 90 / 5 | 26,837.06 / 15,912 | 15.56 / 0 | 7,300.88 / 0 |
| TLS 1.2 ClientHello, one zero | 10,887,172 | 2,893,229 | -73.55% | 90 / 4 | 26,821.19 / 7,792 | 13.53 / 0 | 3,208.94 / 0 |
| TLS 1.2 ClientHello, three zeros | 10,556,825 | 2,818,764 | -73.31% | 90 / 5 | 26,821.19 / 15,896 | 13.5 / 0 | 3,201.75 / 0 |
| TLS 1.2 send | 10,481,482 | 2,784,961 | -73.75% | 90 / 5 | 26,821.12 / 15,896 | 13.47 / 0 | 3,192.12 / 0 |
| TLS 1.2 resumed response, three zeros | 3,336,071 | 1,559,273 | -53.23% | 72 / 5 | 24,110 / 10,208 | 9.03 / 0 | 2,954.12 / 0 |
| TLS 1.2 renew flight read | 3,433,090 | 1,588,329 | -53.50% | 72 / 5 | 24,142 / 10,240 | 18 / 1 | 23,415.56 / 4,096 |
| TLS 1.2 renew flight send | 3,396,406 | 1,620,404 | -52.79% | 72 / 5 | 24,110 / 10,208 | 9.25 / 0 | 2,991.56 / 0 |
| TLS 1.3 Finished, three zeros | 4,784,661 | 2,448,742 | -48.92% | 116 / 5 | 31,234.94 / 9,850 | 8.72 / 0 | 2,858.69 / 0 |
| TLS 1.3 first write | 4,776,621 | 2,387,556 | -49.82% | 118 / 7 | 31,348 / 16,769 | 10.34 / 0 | 6,906.62 / 0 |
| TLS 1.3 first read | 4,765,373 | 2,417,326 | -49.59% | 116 / 5 | 31,250.97 / 16,738 | 10.47 / 0 | 6,919.69 / 0 |
| TLS 1.3 paused | 4,791,328 | 2,417,051 | -49.74% | 116 / 5 | 31,250.72 / 16,738 | 10.72 / 0 | 6,948.62 / 0 |
| TLS 1.3 protected read | 4,898,006 | 2,476,207 | -49.77% | 116 / 5 | 31,267.12 / 9,882 | 14.53 / 0 | 15,124.12 / 0 |
| TLS 1.3 finished send | 4,834,954 | 2,536,761 | -47.92% | 116 / 5 | 31,234.88 / 9,850 | 8.53 / 0 | 2,835 / 0 |
| TLS 1.3 blocked send | 4,796,898 | 2,516,101 | -47.82% | 116 / 5 | 31,235.19 / 9,850 | 8.56 / 0 | 2,835.12 / 0 |
| TLS 1.3 ClientHello, one zero | 4,809,739 | 2,507,157 | -47.82% | 116 / 4 | 31,235 / 8,618 | 8.47 / 0 | 2,829.88 / 0 |
| TLS 1.3 ClientHello, three zeros | 4,850,868 | 2,604,285 | -46.07% | 116 / 5 | 31,234.88 / 16,722 | 8.62 / 0 | 2,829.88 / 0 |
| TLS 1.3 send | 4,993,186 | 2,728,550 | -45.26% | 116 / 5 | 31,235.12 / 16,722 | 8.53 / 0 | 2,835.12 / 0 |
| TLS 1.3 second ClientHello, one zero | 5,241,578 | 2,558,245 | -50.79% | 114 / 6 | 30,377.03 / 10,224 | 17.53 / 0 | 3,547.06 / 0 |
| TLS 1.3 second ClientHello, three zeros | 5,230,301 | 2,628,760 | -49.97% | 114 / 7 | 30,376.91 / 18,328 | 17.5 / 0 | 3,530.75 / 0 |
| TLS 1.3 retry send | 5,223,195 | 2,631,668 | -49.79% | 114 / 7 | 30,376.94 / 18,328 | 17.44 / 0 | 3,533.31 / 0 |
| TLS 1.2 bad tag | 11,020,354 | 3,188,375 | -71.02% | 93 / 7 | 26,895.5 / 7,862 | 13.75 / 0 | 3,199.5 / 0 |
| TLS 1.3 bad tag | 5,084,169 | 2,639,213 | -47.95% | 119 / 7 | 31,302.5 / 8,688 | 8.5 / 0 | 2,823.5 / 0 |
| TLS 1.2 post finished | 10,626,324 | 2,792,836 | -73.61% | 94 / 6 | 26,807.44 / 7,872 | 13.44 / 0 | 3,190.88 / 0 |
| TLS 1.2 post short | 10,588,159 | 2,849,000 | -73.27% | 92 / 6 | 26,802.81 / 7,872 | 13.5 / 0 | 3,198.88 / 0 |
| TLS 1.2 post split | 10,698,100 | 2,920,036 | -72.56% | 94 / 7 | 26,806.94 / 7,924 | 13.56 / 0 | 3,206.31 / 0 |
| TLS 1.3 post finished | 5,114,816 | 2,714,968 | -47.85% | 120 / 6 | 30,945.97 / 8,698 | 8.53 / 0 | 2,820.19 / 0 |
| TLS 1.3 post short | 4,946,268 | 2,617,949 | -47.59% | 118 / 6 | 30,937.78 / 8,698 | 8.53 / 0 | 2,803.38 / 0 |
| TLS 1.3 post split | 5,054,811 | 2,682,702 | -47.36% | 120 / 7 | 30,945.94 / 8,750 | 8.69 / 0 | 2,830.25 / 0 |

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
