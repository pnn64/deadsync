# TLS writes spanning multiple records

The previous [native stream](../../crates/deadlib-net/src/tls/client/stream.rs) accepted just 16,384 bytes of a 16,385-byte write. The Rustls 0.23.49 stream accepted all 16,385 and sent two records. Both eventually delivered the full payload with write_all, but the return value and the amount buffered when a socket stalled differed.

The native client now accepts up to 65,536 bytes in a call and splits the plaintext into records of at most 16,384 bytes. A queued TLS 1.3 KeyUpdate occupies the first 27 bytes of that budget, leaving 65,509. A write seals the entire batch before submitting it to the transport. A retryable short write queues the unsent ciphertext. The next write drains that queue first, including when its input is empty.

## Behavior

The [loopback test](../../tools/tls-reference/writes.rs) compares the return value, ciphertext byte count, flush result while blocked and final byte count after retry. The peer decrypts and checks the full message and a trailing marker. Each fixture covers 19 lengths from zero to 131,073 bytes plus 11 write limits, repeated for TLS 1.2, TLS 1.3 and TLS 1.3 with a requested key update. All 450 comparisons passed across RSA, P-256, P-384, P-521 and Ed25519 fixtures.

The [native tests](../../crates/deadlib-net/src/tls/client/tests.rs) also decrypt each ChaCha20-Poly1305 record after stopping at several points within and between records. They check that the notification uses the previous key, that the application records use the next key and that retrying preserves their sequence. These cases cover writable and temporarily blocked transports. They do not establish parity for permanent transport failures or every interleaving of reads and writes.

## Changes from the previous native stream

A local release harness compiled the previous and current writers into one executable with the same AES-256-GCM implementation. Both writers sent data with write_all followed by flush to a loopback socket. A separate thread drained the socket and checked the total ciphertext length. The timed client did no reads. The table gives first-run median cycles per operation and median paired changes from three runs of 96 alternating pairs of 32 writes.

| Write | Previous cycles | Current cycles | Change | Second run | Third run |
| --- | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 64 B | 35,943 | 32,898 | -9.93% | -15.72% | -10.48% |
| TLS 1.2 16 KiB | 67,970 | 67,462 | -2.06% | -0.01% | -0.39% |
| TLS 1.2 16 KiB + 1 B | 98,381 | 68,673 | -30.11% | -30.18% | -29.88% |
| TLS 1.2 64 KiB | 265,928 | 160,465 | -39.67% | -39.82% | -39.77% |
| TLS 1.2 64 KiB + 1 B | 296,181 | 186,716 | -36.84% | -37.40% | -35.83% |
| TLS 1.3 64 B | 35,871 | 31,279 | -13.57% | -15.16% | -12.18% |
| TLS 1.3 16 KiB | 66,056 | 65,665 | +0.26% | -0.47% | -0.79% |
| TLS 1.3 16 KiB + 1 B | 97,750 | 68,316 | -30.27% | -29.79% | -30.33% |
| TLS 1.3 64 KiB | 267,787 | 161,864 | -39.61% | -39.31% | -39.36% |
| TLS 1.3 64 KiB + 1 B | 309,920 | 194,093 | -36.26% | -35.57% | -37.44% |

The first implementation used a 64 KiB buffer for every write larger than a record. In a separate in-memory comparison, clearing that buffer for a 16,385-byte message cost about 26% more cycles than the previous writer. The final implementation uses separate stack frames with plaintext capacities of 1, 16, 32 and 64 KiB. Header, authentication and KeyUpdate space bring the largest array to 65,652 bytes. The buffer only lives during a write.

The following results isolate encryption and buffer preparation by replacing the socket with an in-memory sink that observes the ciphertext through black_box. Each run used 96 alternating pairs of 128 writes. Large batches still cost more CPU in this test. Over loopback they avoid separate transport writes for each record.

| Write | Previous cycles | Current cycles | Change | Second run | Third run |
| --- | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 64 B | 704 | 310 | -55.34% | -55.05% | -55.22% |
| TLS 1.2 16 KiB | 14,301 | 14,555 | +1.03% | +0.32% | -0.81% |
| TLS 1.2 16 KiB + 1 B | 15,217 | 15,368 | +2.30% | +6.01% | +0.26% |
| TLS 1.2 64 KiB | 58,222 | 59,629 | +2.85% | +3.88% | +2.78% |
| TLS 1.2 64 KiB + 1 B | 58,888 | 59,438 | +1.61% | +2.80% | +2.71% |
| TLS 1.3 64 B | 721 | 312 | -54.62% | -54.25% | -54.18% |
| TLS 1.3 16 KiB | 14,352 | 14,524 | +1.31% | -2.87% | -0.21% |
| TLS 1.3 16 KiB + 1 B | 15,146 | 15,484 | +1.92% | +5.28% | +3.53% |
| TLS 1.3 64 KiB | 57,262 | 58,694 | +2.75% | +3.46% | +3.85% |
| TLS 1.3 64 KiB + 1 B | 58,375 | 59,806 | +2.16% | +3.19% | +2.45% |

## Blocked sockets

A local transport that returned WouldBlock before taking any data forced the client to save the complete encrypted batch. Each fresh stream made one allocation and zero reallocations for that first stall. The following 32 identical stalls reused that allocation with no further allocations or growth. Increasing the size of a later blocked batch can grow the retained vector.

| Write | Previous retained B | Current retained B |
| --- | ---: | ---: |
| TLS 1.2 64 B | 93 | 93 |
| TLS 1.2 16 KiB | 16,413 | 16,413 |
| TLS 1.2 16 KiB + 1 B | 16,413 | 16,443 |
| TLS 1.2 64 KiB | 16,413 | 65,652 |
| TLS 1.3 64 B | 86 | 86 |
| TLS 1.3 16 KiB | 16,406 | 16,406 |
| TLS 1.3 16 KiB + 1 B | 16,406 | 16,429 |
| TLS 1.3 64 KiB | 16,406 | 65,624 |

## Encryption and buffering against Rustls

A local release harness negotiated a connection with the same P-256 server, exchanged a one-byte probe and switched the transport to an in-memory sink. The sink observed the ciphertext with black_box. Each timed operation used write_all and flush without a response. These two runs each used 96 alternating pairs of 64 writes. The results include record preparation and encryption, excluding the handshake and network calls.

| Write | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| TLS 1.2 64 B | 1,001 | 360 | -64.11% | -63.07% |
| TLS 1.2 1 KiB | 1,684 | 991 | -39.36% | -38.16% |
| TLS 1.2 16 KiB | 17,063 | 13,724 | -18.67% | -17.69% |
| TLS 1.2 16 KiB + 1 B | 17,790 | 14,773 | -14.71% | -11.57% |
| TLS 1.2 64 KiB | 79,346 | 59,555 | -26.78% | -23.46% |
| TLS 1.2 64 KiB + 1 B | 72,625 | 59,100 | -18.09% | -18.54% |
| TLS 1.3 64 B | 1,077 | 369 | -65.68% | -65.52% |
| TLS 1.3 1 KiB | 1,996 | 1,173 | -41.07% | -37.21% |
| TLS 1.3 16 KiB | 17,730 | 14,418 | -17.38% | -20.93% |
| TLS 1.3 16 KiB + 1 B | 18,908 | 16,003 | -16.16% | -13.67% |
| TLS 1.3 64 KiB | 70,535 | 59,337 | -16.46% | -18.03% |
| TLS 1.3 64 KiB + 1 B | 71,231 | 59,232 | -17.19% | -17.03% |

## Release comparison with Rustls

The [benchmark](../../tools/tls-reference/bench.rs) used a P-256 loopback peer, Rustls 0.23.49 with AWS-LC and the native client. Client-thread cycles cover four connections per handshake batch or 32 round trips per established batch. Both runs used 96 alternating pairs after warmup. Each established round trip sends the entire message, flushes, then reads and verifies the echo. The KeyUpdate case processes a new request per round trip. Changes are medians of paired ratios. Cycle counts are first-run medians per operation.

| Workload | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,463,593 | 2,728,467 | -73.97% | -72.92% |
| TLS 1.2 resumed | 3,303,447 | 1,482,585 | -55.44% | -52.33% |
| TLS 1.2 64 B | 135,394 | 123,815 | -9.01% | -8.82% |
| TLS 1.2 16 KiB | 223,581 | 174,002 | -21.80% | -20.25% |
| TLS 1.2 16 KiB + 1 B | 226,064 | 188,571 | -16.94% | -14.93% |
| TLS 1.2 64 KiB | 436,664 | 370,454 | -14.56% | -15.44% |
| TLS 1.2 64 KiB + 1 B | 486,535 | 413,264 | -15.30% | -14.66% |
| TLS 1.3 full | 4,745,672 | 2,313,091 | -51.54% | -49.37% |
| TLS 1.3 resumed | 2,679,848 | 1,820,121 | -33.38% | -28.01% |
| TLS 1.3 64 B | 135,850 | 124,484 | -8.87% | -8.56% |
| TLS 1.3 16 KiB | 222,758 | 182,497 | -18.15% | -18.41% |
| TLS 1.3 16 KiB + 1 B | 224,223 | 188,688 | -15.05% | -16.51% |
| TLS 1.3 64 KiB | 429,661 | 364,984 | -15.21% | -11.61% |
| TLS 1.3 64 KiB + 1 B | 462,137 | 401,980 | -13.24% | -14.93% |
| TLS 1.3 64 KiB with KeyUpdate | 565,940 | 475,564 | -16.13% | -13.91% |

## Heap use

Each cell gives Rustls / native. These measurements cover the loopback benchmark with writable sockets. A separate build counted Rust allocations on the client thread. Internal C allocations by AWS-LC are outside the counters. Growth counts only increases in allocation size during reallocation. Live deltas and peaks cover the whole batch. Bytes/op counts initial allocation sizes separately from growth.

| Workload | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B | Peak B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,819 / 7,744 | 13.66 / 0 | 3,213.88 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,900 / 7,744 | 8.41 / 0 | 2,784.25 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.2 16 KiB + 1 B | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,443 / 0 |
| TLS 1.2 64 KiB | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 65,652 / 0 |
| TLS 1.2 64 KiB + 1 B | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 65,652 / 0 |
| TLS 1.3 full | 116 / 4 | 31,232.12 / 8,570 | 8.34 / 0 | 2,805.94 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 resumed | 124 / 4 | 30,608 / 8,608 | 14.69 / 0 | 5,557.62 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| TLS 1.3 16 KiB + 1 B | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,429 / 0 |
| TLS 1.3 64 KiB | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 65,624 / 0 |
| TLS 1.3 64 KiB + 1 B | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 65,624 / 0 |
| TLS 1.3 64 KiB with KeyUpdate | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 65,597 / 0 |

## Validation and reproduction

The commands below run the native tests and reproduce the Rustls loopback and heap comparisons. The earlier native writer and in-memory controls used separate local harnesses.

The native networking crate passed 211 tests. The default and combined feature builds passed 212 each. The native online and updater libraries passed 753 tests with one live test ignored. Windows 7 x64 and x86 targets passed 208 and 204 library tests on the development host. Actual Windows 7 execution remains unverified. Compile checks passed for Windows x86 and ARM64, Linux and macOS x64 and ARM64, and FreeBSD x64.

The extra P-384, P-521 and Ed25519 runs also covered message ordering, [handshake bounds](2026-12-14-tls-reader.md), key shares, encrypted extensions, Finished and post-handshake messages.

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The native build has no third-party TLS dependencies. Existing differences in [ticket lifetime](2026-12-13-tls-tickets.md) and [retry groups](2026-12-14-tls-retry.md) remain.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --native-only --require-candidate --writes --pairs 96
```
