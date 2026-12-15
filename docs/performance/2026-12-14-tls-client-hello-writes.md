# Resuming interrupted ClientHello writes

Rustls remains the production default. The opt-in [native handshake](../../crates/deadlib-net/src/tls/client/handshake.rs) now retains both ClientHello exchanges across WouldBlock, TimedOut and Interrupted write errors. The [record writer](../../crates/deadlib-net/src/tls/client/wire.rs) tracks bytes accepted by the transport, including headers and the optional compatibility ChangeCipherSpec. A failed flush leaves the accepted bytes consumed. Retrying preserves the original key exchange, session offer, transcript and any partial server response.

## Comparison coverage

The [loopback checks](../../tools/tls-reference/checks.rs) run 23 cases for the initial ClientHello under each protocol and 26 cases for TLS 1.3 with a server-requested X25519 retry. They stop after 0, 3, 6, 12 and 100 bytes, interrupt flushes, and pause reads of the second ServerHello. Both clients must expose the expected flush result, complete the same handshake kind and exchange application data. A partial write followed by WouldBlock can be retried in the same call. TimedOut and Interrupted surface immediately.

The [cookie checks](../../tools/tls-reference/keyshare13/retry.rs) pause a second ClientHello seven times across three records while echoing a 32 KiB cookie. The cases exercise a cookie alone, a switch to X25519 and a repeated P-384 group. The native [framing test](../../crates/deadlib-net/src/tls/client/tests.rs) compares the entire accepted prefix after every interruption and checks that retrying after a failed final flush emits no extra bytes.

The release comparisons passed with P-256, P-384, P-521, RSA and Ed25519 test certificates. Each run included all 72 interruption cases and 129 retry comparisons.

## Windows x64 release results

The interrupted send rows inject WouldBlock twice at byte 12 and include a successful one-byte round trip. The retry row includes the initial exchange and the second ClientHello. The paused ServerHello rows repeat the [earlier read benchmark](2026-12-14-tls-deferred.md).

The reference is Rustls 0.23.49 with AWS-LC. Both builds use optimization level 3, fat LTO and one codegen unit. Each timing is the median client-thread cycles per operation over 48 alternating pairs. Change is the median paired ratio minus one. The loopback server runs on another thread. Full and resumed rows include opening a socket and exchanging a byte. HTTPS polls and WSS messages use established connections.

Heap entries show Rustls / native per operation from a separate instrumented executable linked with the same release libraries. Bytes count initial requests. Growth sums positive reallocation deltas. Rust allocator counters exclude internal C allocations and stack storage.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 9,999,652 | 2,669,285 | -73.47% | 90 / 4 | 26,823.19 / 7,744 | 13.59 / 0 | 3,216.44 / 0 |
| TLS 1.2 resumed | 3,250,302 | 1,472,543 | -54.72% | 69 / 4 | 22,904 / 7,744 | 8.47 / 0 | 2,792 / 0 |
| TLS 1.2 64 B | 132,434 | 122,886 | -7.03% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16 KiB | 228,297 | 180,655 | -21.06% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,479,666 | 2,020,827 | -55.28% | 116 / 4 | 31,237.91 / 8,570 | 8.59 / 0 | 2,835.31 / 0 |
| TLS 1.3 resumed | 2,510,750 | 1,638,623 | -35.04% | 124 / 4 | 30,614 / 8,608 | 15.06 / 0 | 5,593.12 / 0 |
| TLS 1.3 64 B | 133,645 | 120,680 | -9.66% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16 KiB | 218,289 | 179,709 | -17.45% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 paused ServerHello | 10,132,367 | 2,694,500 | -73.59% | 90 / 5 | 26,838.81 / 15,864 | 15.56 / 0 | 7,306.75 / 0 |
| TLS 1.2 interrupted send | 9,974,958 | 2,647,307 | -73.56% | 90 / 5 | 26,822.62 / 15,848 | 13.41 / 0 | 3,192.31 / 0 |
| TLS 1.3 paused ServerHello | 4,535,172 | 2,128,299 | -53.37% | 116 / 5 | 31,253.91 / 16,690 | 10.62 / 0 | 6,937.06 / 0 |
| TLS 1.3 interrupted send | 4,625,990 | 2,151,594 | -53.35% | 116 / 5 | 31,238.09 / 16,674 | 8.56 / 0 | 2,831.62 / 0 |
| TLS 1.3 interrupted retry send | 4,722,186 | 2,283,622 | -52.27% | 114 / 7 | 30,378.03 / 18,280 | 17.41 / 0 | 3,519.81 / 0 |
| TLS 1.2 HTTPS | 157,193 | 148,848 | -6.85% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 134,787 | 125,595 | -7.06% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 154,580 | 145,642 | -5.83% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 136,965 | 125,506 | -7.94% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |

All 17 workloads used fewer median paired client cycles with native TLS. None of the native workloads reallocated. Compared with the previous native measurement, a paused ServerHello still takes five allocations and now requests 112 more bytes to hold the additional retry state. Uninterrupted full and resumed native handshakes still take four allocations with the same byte counts.

## Limits

The comparison covers flush-driven hello exchanges on loopback. It does not establish parity for all combinations of partial reads, writes and nonblocking polling. The [follow-up TLS 1.3 checks](2026-12-14-tls-protected-io.md) cover interrupted encrypted handshake messages. The [TLS 1.2 tests](2026-12-14-tls12-io.md) cover interruptions after ServerHello in full and resumed handshakes. The native client now [obtains initial randomness at connection creation](2026-12-14-tls-open-entropy.md). The public TLS configuration type still differs between builds.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
py tools/tls-reference/run.py --require-candidate --retry --pairs 48
```
