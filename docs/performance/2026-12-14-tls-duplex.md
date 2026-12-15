# TLS replies during a blocked write

The first comparison reproduced a stalled read. The peer had already sent a two-byte reply. Rustls 0.23.49 delivered both bytes while the client still had ciphertext queued. The native stream retried the write and returned WouldBlock without polling the input.

The [native stream](../../crates/deadlib-net/src/tls/client/stream.rs) now polls for incoming data when an established connection cannot write any bytes and has no plaintext buffered. If the socket accepted part of the output, the stream flushes that progress first. A blocked write polls at most one incoming fragment per round, retrying interruptions. Reads can continue across fragments. A subsequent write counts the remaining ciphertext against the 64 KiB send limit and appends records in order. The [record reader](../../crates/deadlib-net/src/tls/client/wire.rs) reuses the full input buffer once all bytes have been consumed.

## Checks

The [loopback test](../../tools/tls-reference/duplex.rs) sends a reply before the peer consumes two client messages. For each read, write and flush it compares the result and transport call counts against Rustls. The server verifies both client bytes in order, and the client verifies the complete reply followed by the acknowledgment.

Each version uses five input conditions and four timing patterns. The socket supplies a complete record, a one-byte or six-byte prefix, WouldBlock or TimedOut. Input can arrive on the first write or the next operation, including after a three-byte partial write. Each P-256 and RSA fixture passed 60 cases for TLS 1.2 and 60 for TLS 1.3.

[Native tests](../../crates/deadlib-net/src/tls/client/tests.rs) compare ciphertext against an uninterrupted TLS 1.2 stream at five send offsets. They verify the exact number of plaintext bytes accepted, a full queue, the final retry and delivery of a second buffered record while output remains blocked.

## Windows x64 release results

The native client used fewer cycles in 59 of 61 workloads and tied in 2. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

The three duplex benchmarks time a full exchange, including the final retry and peer acknowledgment. The read case receives a complete reply while the first write remains blocked. The write case sends three bytes of the first record, then accepts a second message when a reply arrives. The flush case receives six bytes of a record and retries after the socket becomes writable. Each timed batch uses 32 exchanges. The other workloads repeat the [read recovery and application comparisons](2026-12-14-tls-read-recovery.md).

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. The native stream can allocate on the first stall to hold unsent ciphertext. Subsequent exchanges reuse that storage. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,546,152 | 2,688,271 | -74.34% | 90 / 4 | 26,822.62 / 7,744 | 13.47 / 0 | 3,191.38 / 0 |
| TLS 1.2 resumed | 3,244,348 | 1,457,151 | -55.03% | 69 / 4 | 22,904 / 7,744 | 8.44 / 0 | 2,781.5 / 0 |
| TLS 1.2 64 B | 138,079 | 127,783 | -7.28% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 226,527 | 177,946 | -21.92% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 135,099 | 123,575 | -8.43% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 264,813 | 220,652 | -16.77% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 97.32 | 36.55 | -62.31% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 109.43 | 49.94 | -53.54% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 29.90 | 15.33 | -48.75% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 143,762 | 129,677 | -9.92% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 53.13 | 38.13 | -28.15% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 579 | 459 | -20.62% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 317,764 | 288,437 | -9.25% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 324,881 | 275,963 | -15.25% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 329,305 | 298,016 | -9.72% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 16385 B | 231,943 | 192,539 | -16.99% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 442,910 | 376,696 | -15.23% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 486,717 | 412,461 | -15.79% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,693,239 | 2,234,894 | -52.25% | 116 / 4 | 31,237.94 / 8,570 | 8.66 / 0 | 2,850.75 / 0 |
| TLS 1.3 resumed | 2,644,591 | 1,690,754 | -35.80% | 124 / 4 | 30,614 / 8,608 | 15.38 / 0 | 5,643.25 / 0 |
| TLS 1.3 64 B | 136,100 | 125,026 | -8.36% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 229,151 | 177,898 | -22.38% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 134,588 | 125,122 | -7.45% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 288,913 | 216,725 | -25.07% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 96.27 | 39.98 | -58.34% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 110.71 | 49.52 | -54.67% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 29.90 | 15.33 | -48.65% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 146,907 | 131,491 | -10.42% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 53.21 | 38.10 | -28.30% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 581 | 463 | -20.40% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 324,308 | 292,871 | -9.41% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 321,396 | 268,010 | -16.03% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 324,404 | 292,875 | -9.54% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 16385 B | 228,043 | 184,805 | -19.12% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 455,661 | 376,532 | -17.04% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 486,635 | 419,746 | -14.34% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 566,464 | 482,780 | -14.94% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 159,408 | 149,466 | -5.64% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 139,869 | 127,012 | -9.75% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 158,404 | 148,509 | -6.31% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 140,151 | 129,327 | -7.36% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 2,049,170 | 2,895 | -99.86% | 32 / 1 | 14,960 / 1,216 | 7.59 / 0 | 2,793.12 / 0 |
| Open and send | 2,032,234 | 279,605 | -86.15% | 33 / 3 | 19,056 / 7,360 | 7.5 / 0 | 2,786.19 / 0 |
| TLS 1.2 flight read | 10,712,506 | 2,808,146 | -74.00% | 90 / 5 | 26,854.94 / 10,032 | 20.47 / 0 | 19,582.31 / 0 |
| TLS 1.2 flight send | 10,579,598 | 2,832,483 | -73.29% | 90 / 5 | 26,822.94 / 10,000 | 13.41 / 0 | 3,183.75 / 0 |
| TLS 1.2 first write | 10,495,557 | 2,767,538 | -73.79% | 92 / 7 | 26,936 / 15,895 | 15.59 / 0 | 7,312.12 / 0 |
| TLS 1.2 first read | 10,628,711 | 2,825,404 | -73.32% | 90 / 5 | 26,839.12 / 15,864 | 15.59 / 0 | 7,298.75 / 0 |
| TLS 1.2 paused | 10,698,402 | 2,829,273 | -73.60% | 90 / 5 | 26,839.31 / 15,864 | 15.59 / 0 | 7,297.31 / 0 |
| TLS 1.2 send | 10,848,842 | 2,888,208 | -73.27% | 90 / 5 | 26,823.25 / 15,848 | 13.44 / 0 | 3,188 / 0 |
| TLS 1.2 renew flight read | 3,581,444 | 1,649,048 | -53.61% | 72 / 5 | 24,144 / 10,192 | 18.31 / 0 | 23,488 / 0 |
| TLS 1.2 renew flight send | 3,406,969 | 1,620,980 | -52.60% | 72 / 5 | 24,112 / 10,160 | 9.28 / 0 | 2,992.75 / 0 |
| TLS 1.3 first write | 6,391,345 | 3,020,402 | -49.86% | 118 / 7 | 31,350.97 / 16,721 | 10.44 / 0 | 6,922.75 / 0 |
| TLS 1.3 first read | 7,690,896 | 4,114,747 | -47.13% | 116 / 5 | 31,253.72 / 16,690 | 10.5 / 0 | 6,936.38 / 0 |
| TLS 1.3 paused | 4,931,808 | 2,608,593 | -46.95% | 116 / 5 | 31,254.09 / 16,690 | 10.5 / 0 | 6,921.94 / 0 |
| TLS 1.3 protected read | 4,914,797 | 2,539,204 | -47.78% | 116 / 5 | 31,270.06 / 9,834 | 14.5 / 0 | 15,107.56 / 0 |
| TLS 1.3 finished send | 4,798,078 | 2,520,464 | -47.75% | 116 / 5 | 31,237.84 / 9,802 | 8.47 / 0 | 2,821.75 / 0 |
| TLS 1.3 blocked send | 4,790,120 | 2,499,721 | -47.68% | 116 / 5 | 31,237.78 / 9,802 | 8.53 / 0 | 2,817.94 / 0 |
| TLS 1.3 send | 4,770,256 | 2,557,449 | -46.38% | 116 / 5 | 31,238.03 / 16,674 | 8.53 / 0 | 2,829.19 / 0 |
| TLS 1.3 retry send | 4,983,034 | 2,494,974 | -49.75% | 114 / 7 | 30,378.12 / 18,280 | 17.47 / 0 | 3,541.25 / 0 |

## Scope

Rustls remains the production default. These checks cover established streams and the listed error sequences. They do not establish parity for arbitrary provider settings or every ordering of application data, pending output and shutdown.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
cargo check --locked --offline --bin deadsync --no-default-features --features native-tls --target-dir target/native-tls
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
```
