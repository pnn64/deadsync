# Empty reads and writes on established TLS streams

Before this change an empty native read returned `Ok(0)` even when Rustls 0.23.49 reported `WouldBlock`. An empty write could also skip an incoming reply. The [native stream](../../crates/deadlib-net/src/tls/client/stream.rs) now prepares plaintext on empty reads without consuming it. An empty write drains previously accepted output and handles a pending KeyUpdate. If it has no new record to send and no plaintext waiting, it polls the transport once, retrying interruptions. Both operations preserve partial records and buffered plaintext.

## Behavioral checks

The [comparison](../../tools/tls-reference/empty_io.rs) uses a loopback connection and controls reads after the handshake. Each protocol version runs 21 scenarios per client and certificate fixture.

- For each operation, the socket returns WouldBlock, TimedOut, Interrupted followed by WouldBlock, UnexpectedEof or ConnectionReset. Reads report the error. Writes return zero after the best-effort poll.
- For each operation, the peer's reply is split after 1, 3, 5, 6 or 12 bytes. The test checks transport call counts, then verifies that repeated empty operations preserve the entire reply and leave the socket untouched once plaintext is available.
- When the socket returns zero bytes without a close notification, the empty read succeeds and the following nonempty read reports UnexpectedEof.

The [native tests](../../crates/deadlib-net/src/tls/client/tests.rs) also split a TLS 1.2 record at every offset, check that an empty write processes a clean close notification only once and verify that a blocked write cannot hide previously buffered plaintext. Both P-256 and RSA fixtures passed all 42 comparisons across TLS 1.2 and TLS 1.3.

## Buffered reads

The first implementation used the same path for empty reads and reads that needed another record. An empty read with plaintext available took 18.5 cycles for TLS 1.2 and 18.1 for TLS 1.3, compared with 4.2 for Rustls in both cases. The stream now distinguishes buffered application data from partial protocol messages, closure and failure. This lets a read return directly from the current plaintext without calling the transport code. That change reduced the cost to 5.0 cycles against 4.3 for Rustls. The final implementation also keeps handshake retries and transport reads outside the buffered path. It uses the existing record buffer.

## Windows x64 release results

The native client used fewer cycles in 47 of 49 workloads. Both buffered empty reads tied at 4.29 cycles. No workload increased the number of Rust allocations, the allocated bytes, the number of reallocations or the positive growth in bytes. Both implementations allocated nothing in all eight empty I/O cases.

The P-256 fixture uses separate client and server threads. Both builds use optimization level 3, fat LTO and one codegen unit. Cycles are client-thread medians per operation over 48 alternating pairs. Change is the median paired ratio minus one. Empty calls run in batches of 4,096 on established connections. The blocked case injects WouldBlock in memory. The buffered case leaves a two-byte reply unread. These timings exclude socket wait time for the empty operations.

Heap columns show Rustls / native per operation from a separate instrumented build. The counters measure client-thread Rust allocations after warmup, excluding C allocations and stack space. Growth sums positive reallocation deltas. The [write retry measurements](2026-12-14-tls-write-errors.md) describe the two failed-write workloads. The [first I/O tests](2026-12-14-tls-first-io.md) cover reads and writes while a handshake is incomplete.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,612,276 | 2,694,692 | -74.80% | 90 / 4 | 26,823.44 / 7,744 | 13.5 / 0 | 3,195.75 / 0 |
| TLS 1.2 resumed | 3,359,091 | 1,456,959 | -56.71% | 69 / 4 | 22,904 / 7,744 | 8.5 / 0 | 2,787.19 / 0 |
| TLS 1.2 64 B | 140,850 | 129,296 | -8.31% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 227,680 | 181,105 | -20.12% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 140,676 | 129,145 | -9.68% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 269,121 | 228,259 | -15.11% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 97.26 | 72.13 | -25.08% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 118.06 | 75.08 | -36.40% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 42.04 | 18.49 | -55.97% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16385 B | 229,213 | 191,322 | -16.30% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 484,731 | 381,409 | -20.09% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 508,606 | 422,826 | -17.23% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,679,987 | 2,232,863 | -52.37% | 116 / 4 | 31,238.03 / 8,570 | 8.53 / 0 | 2,830.62 / 0 |
| TLS 1.3 resumed | 2,676,254 | 1,746,424 | -34.62% | 124 / 4 | 30,614 / 8,608 | 15.31 / 0 | 5,638.5 / 0 |
| TLS 1.3 64 B | 141,907 | 130,325 | -7.78% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 231,243 | 187,741 | -18.22% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 136,731 | 124,813 | -8.28% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 293,523 | 221,379 | -24.35% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 101.04 | 72.37 | -24.95% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 119.85 | 75.08 | -36.76% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 42.12 | 18.46 | -56.11% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16385 B | 238,394 | 199,584 | -16.04% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 440,941 | 382,036 | -13.36% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 483,826 | 414,221 | -13.76% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 580,770 | 488,336 | -16.81% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 162,029 | 152,899 | -5.76% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 142,696 | 131,926 | -7.41% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 163,737 | 153,938 | -5.58% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 145,460 | 133,532 | -7.61% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 2,041,151 | 2,816 | -99.86% | 32 / 1 | 14,960 / 1,216 | 7.56 / 0 | 2,790.81 / 0 |
| Open and send | 2,045,421 | 287,833 | -85.96% | 33 / 3 | 19,056 / 7,360 | 7.56 / 0 | 2,788.75 / 0 |
| TLS 1.2 flight read | 11,277,197 | 3,009,757 | -73.26% | 90 / 5 | 26,852.94 / 10,032 | 20.5 / 0 | 19,581.44 / 0 |
| TLS 1.2 flight send | 11,083,735 | 3,057,937 | -72.32% | 90 / 5 | 26,820.88 / 10,000 | 13.56 / 0 | 3,208.56 / 0 |
| TLS 1.2 first write | 11,081,320 | 2,947,282 | -73.60% | 92 / 7 | 26,933.88 / 15,895 | 15.62 / 0 | 7,312.69 / 0 |
| TLS 1.2 first read | 10,705,756 | 2,714,118 | -74.71% | 90 / 5 | 26,837 / 15,864 | 15.47 / 0 | 7,290.81 / 0 |
| TLS 1.2 paused | 10,677,989 | 2,744,957 | -74.35% | 90 / 5 | 26,837.12 / 15,864 | 15.5 / 0 | 7,301.19 / 0 |
| TLS 1.2 send | 10,674,697 | 2,790,613 | -73.93% | 90 / 5 | 26,821.06 / 15,848 | 13.56 / 0 | 3,193.38 / 0 |
| TLS 1.2 renew flight read | 3,441,732 | 1,550,685 | -55.09% | 72 / 5 | 24,142 / 10,192 | 17.94 / 0 | 23,407.31 / 0 |
| TLS 1.2 renew flight send | 3,405,049 | 1,570,605 | -53.93% | 72 / 5 | 24,110 / 10,160 | 9.09 / 0 | 2,963.12 / 0 |
| TLS 1.3 first write | 4,781,506 | 2,308,344 | -51.77% | 118 / 7 | 31,347.94 / 16,721 | 10.56 / 0 | 6,933.69 / 0 |
| TLS 1.3 first read | 4,745,014 | 2,301,650 | -51.80% | 116 / 5 | 31,251.09 / 16,690 | 10.53 / 0 | 6,926.62 / 0 |
| TLS 1.3 paused | 4,778,597 | 2,327,194 | -51.83% | 116 / 5 | 31,250.91 / 16,690 | 10.44 / 0 | 6,916 / 0 |
| TLS 1.3 protected read | 4,881,241 | 2,389,587 | -51.40% | 116 / 5 | 31,267 / 9,834 | 14.5 / 0 | 15,112.5 / 0 |
| TLS 1.3 finished send | 4,804,937 | 2,375,374 | -50.83% | 116 / 5 | 31,235.09 / 9,802 | 8.66 / 0 | 2,845.5 / 0 |
| TLS 1.3 blocked send | 4,797,090 | 2,376,609 | -50.11% | 116 / 5 | 31,235 / 9,802 | 8.56 / 0 | 2,831.19 / 0 |
| TLS 1.3 send | 4,815,748 | 2,462,598 | -48.82% | 116 / 5 | 31,234.81 / 16,674 | 8.41 / 0 | 2,814 / 0 |
| TLS 1.3 retry send | 5,010,142 | 2,438,919 | -51.41% | 114 / 7 | 30,376.94 / 18,280 | 17.56 / 0 | 3,545.88 / 0 |

## Scope

Rustls remains the production default. The checks cover established connections under the listed transport conditions. They do not establish parity for every ordering of reads, writes, alerts and shutdown, or arbitrary Rustls providers and verifiers.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
```
