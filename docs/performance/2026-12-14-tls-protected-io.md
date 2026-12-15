# Interrupted TLS 1.3 handshakes after ServerHello

Rustls remains the production default. The opt-in [native TLS client](../../crates/deadlib-net/src/tls/client/handshake/protected.rs) can resume the encrypted handshake after a timeout or nonblocking pause. It keeps the record receiver, transcript and partial messages together. An optional CertificateRequest that spans records passes its type check once. If CertificateVerify arrives late, the client can recover the leaf from the previously validated message without repeating chain validation or hashing the certificate twice.

The client verifies the server Finished before preparing its reply. If a write stops, the next call continues with the remaining ciphertext. When a repeated write would block, the client polls for input and retains any received bytes for the normal record reader. A failed flush leaves the accepted bytes consumed.

## Comparison coverage

The [loopback tests](../../tools/tls-reference/protected_io.rs) inject TimedOut and WouldBlock inside the header and body of each encrypted handshake record. Twelve full and resumed cases cover AES-128-GCM, AES-256-GCM and ChaCha20-Poly1305 with normal records and a 128-byte fragment limit. Another case uses a 96-byte limit with a client certificate request. A negative case compares rejection of an invalid Finished after the pauses.

The 23 write cases include failed flushes and interruptions at 0, 3, 6, 12 and 48 bytes. They check the operation result and a subsequent one-byte application exchange. The [native tests](../../crates/deadlib-net/src/tls/client/tests.rs) also check split requests, the exact transmitted prefix and preservation of two records buffered during a blocked write.

The release comparisons passed with P-256, P-384, P-521, RSA and Ed25519 certificates. Each run included all 37 protected handshake cases.

## Windows x64 release results

The protected read benchmark runs the repeated header and body interruptions. The Finished write benchmark injects two timeouts at byte 12. The blocked write benchmark injects WouldBlock twice at byte 12 followed by a read timeout. All three include a full handshake and application exchange. The remaining workloads repeat the [earlier measurements](2026-12-14-tls-client-hello-writes.md).

The reference is Rustls 0.23.49 with AWS-LC. Both builds use optimization level 3, fat LTO and one codegen unit. Each timing is the median client-thread cycles per operation over 48 alternating pairs. Change is the median paired ratio minus one. The loopback server runs on another thread. Full and resumed rows include opening a socket and exchanging a byte. HTTPS polls and WSS messages use established connections.

Heap entries show Rustls / native per operation from a separate instrumented executable linked with the same release libraries. Bytes count initial requests. Growth sums positive reallocation deltas. Rust allocator counters exclude internal C allocations and stack storage.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,091,760 | 2,686,927 | -73.67% | 90 / 4 | 26,821.12 / 7,744 | 13.62 / 0 | 3,209.69 / 0 |
| TLS 1.2 resumed | 3,298,234 | 1,506,511 | -54.36% | 69 / 4 | 22,902 / 7,744 | 8.41 / 0 | 2,775.5 / 0 |
| TLS 1.2 64 B | 133,909 | 122,522 | -7.20% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16 KiB | 212,627 | 171,625 | -19.66% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,663,662 | 2,216,127 | -52.01% | 116 / 4 | 31,235.03 / 8,570 | 8.69 / 0 | 2,854.06 / 0 |
| TLS 1.3 resumed | 2,629,912 | 1,787,663 | -32.13% | 124 / 4 | 30,611 / 8,608 | 15 / 0 | 5,593.88 / 0 |
| TLS 1.3 64 B | 134,389 | 121,263 | -10.11% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16 KiB | 214,860 | 176,276 | -18.54% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 paused ServerHello | 10,167,377 | 2,762,654 | -72.68% | 90 / 5 | 26,837 / 15,864 | 15.59 / 0 | 7,301.06 / 0 |
| TLS 1.2 interrupted send | 10,268,649 | 2,794,921 | -73.07% | 90 / 5 | 26,820.69 / 15,848 | 13.44 / 0 | 3,197.88 / 0 |
| TLS 1.3 paused ServerHello | 4,659,601 | 2,279,233 | -51.07% | 116 / 5 | 31,250.97 / 16,690 | 10.56 / 0 | 6,931.31 / 0 |
| TLS 1.3 interrupted protected reads | 4,811,467 | 2,290,510 | -52.59% | 116 / 5 | 31,259.03 / 9,834 | 14.62 / 0 | 15,126.12 / 0 |
| TLS 1.3 interrupted Finished | 4,639,215 | 2,309,058 | -50.35% | 116 / 5 | 31,234.81 / 9,802 | 8.44 / 0 | 2,817.38 / 0 |
| TLS 1.3 blocked Finished + read timeout | 4,610,982 | 2,336,002 | -49.51% | 116 / 5 | 31,234.81 / 9,802 | 8.5 / 0 | 2,821.12 / 0 |
| TLS 1.3 interrupted send | 4,766,332 | 2,395,156 | -49.77% | 116 / 5 | 31,235.09 / 16,674 | 8.25 / 0 | 2,796.62 / 0 |
| TLS 1.3 interrupted retry send | 4,809,217 | 2,391,069 | -50.63% | 114 / 7 | 30,376.97 / 18,280 | 17.56 / 0 | 3,539.62 / 0 |
| TLS 1.2 HTTPS | 155,440 | 146,297 | -6.08% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 137,133 | 127,053 | -7.53% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 153,458 | 145,186 | -6.31% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 137,904 | 124,631 | -8.52% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |

All 20 native workloads used fewer median paired cycles than the Rustls reference. Uninterrupted full and resumed native handshakes retained their previous four allocations. Each protected handshake benchmark used five native allocations with no reallocations, including when multiple interruptions occurred.

## Limits

The measurements cover flush-driven handshakes on Windows x64 loopback. Other combinations of nonblocking reads and writes remain unverified. The [TLS 1.2 tests](2026-12-14-tls12-io.md) cover interruptions after ServerHello in full and resumed handshakes. The native client now [obtains initial randomness at connection creation](2026-12-14-tls-open-entropy.md). The public TLS configuration type still differs between builds.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
py tools/tls-reference/run.py --require-candidate --finished --pairs 48
```
