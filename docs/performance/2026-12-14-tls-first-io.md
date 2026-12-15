# Application reads and writes during a TLS handshake

Rustls remains the production default. In the [opt-in native connector](../../crates/deadlib-net/src/tls/client/connector.rs), a WouldBlock after reading part of the server flight now completes one poll. The previous native write returned WouldBlock in a case where Rustls accepted a byte. A read could also report WouldBlock before reaching the next transport error.

| On partial read progress followed by WouldBlock | Action |
| --- | --- |
| Read | Continue polling until more input is needed without progress, a different error occurs or plaintext is ready. |
| Write | Accept up to the remaining 64 KiB budget and attempt one more round of handshake I/O. Report the accepted length even when that round fails. |
| Flush | Flush the transport and retain the incomplete handshake. |

Without read progress, WouldBlock is returned to the caller. The [pending buffer](../../crates/deadlib-net/src/tls/client/stream.rs) keeps the boundaries between accepted writes. Plaintext is sealed only after successful authentication and both Finished messages. Pending copies are wiped on drop. A retry sends only the unsent ciphertext. A fatal authentication error encountered after accepting data is reported by the next operation.

## Verification

The [loopback checks](../../tools/tls-reference/pending.rs) passed with P-256, P-384, P-521, RSA and Ed25519 certificates. Each TLS version ran these 18 comparisons against Rustls.

- Eight read and write cases pause at offsets 0, 3, 12 and 128 of the server flight, then inject a timeout.
- Six queue cases cover empty writes, repeated writes, record fragmentation, short acceptance and the 64 KiB limit. A trailing marker checks delivery order.
- Two cases complete an initial handshake and its resumed successor during the write. The server verifies both handshake kinds.
- Two cases reject an untrusted certificate with and without a timeout between the initial pause and authentication.

The [native tests](../../crates/deadlib-net/src/tls/client/tests.rs) compare ciphertext with a normal stream at eight short-write positions. They also check that dropping a stalled handshake sends none of the accepted plaintext.

## Windows x64 release results

The first read and first write rows use a pause after 12 bytes, followed by a timeout and a one-byte application exchange. The remaining workloads repeat the [earlier measurements](2026-12-14-tls12-io.md).

The reference is Rustls 0.23.49 with AWS-LC. Both builds use optimization level 3, fat LTO and one codegen unit. Each timing is the median client-thread cycles per operation over 48 alternating pairs. Change is the median paired ratio minus one. The loopback server runs on another thread. Full and resumed rows include opening a socket and exchanging a byte. HTTPS polls and WSS messages use established connections.

Heap entries show Rustls / native per operation from a separate instrumented executable linked with the same release libraries. Bytes count initial requests. Growth sums positive reallocation deltas. Rust allocator counters exclude internal C allocations and stack storage.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,724,797 | 2,909,582 | -72.88% | 90 / 4 | 26,820.31 / 7,744 | 13.44 / 0 | 3,179.88 / 0 |
| TLS 1.2 resumed | 3,358,542 | 1,569,645 | -53.70% | 69 / 4 | 22,902 / 7,744 | 8.56 / 0 | 2,796.75 / 0 |
| TLS 1.2 64 B | 135,490 | 124,018 | -8.04% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16 KiB | 222,583 | 175,854 | -20.91% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,640,257 | 2,330,431 | -49.99% | 116 / 4 | 31,234.97 / 8,570 | 8.47 / 0 | 2,826.44 / 0 |
| TLS 1.3 resumed | 2,650,325 | 1,740,745 | -33.97% | 124 / 4 | 30,611 / 8,608 | 14.88 / 0 | 5,594 / 0 |
| TLS 1.3 64 B | 132,708 | 121,963 | -8.53% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16 KiB | 218,433 | 178,694 | -18.10% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 full, interrupted reads | 11,030,259 | 2,882,090 | -73.41% | 90 / 5 | 26,853.25 / 10,032 | 20.53 / 0 | 19,593.06 / 0 |
| TLS 1.2 full, interrupted client write | 11,010,230 | 2,927,334 | -73.61% | 90 / 5 | 26,821.12 / 10,000 | 13.56 / 0 | 3,212.62 / 0 |
| TLS 1.2 first write | 10,634,940 | 2,851,854 | -73.20% | 92 / 7 | 26,934.25 / 15,895 | 15.69 / 0 | 7,319.88 / 0 |
| TLS 1.2 first read | 11,054,953 | 2,926,018 | -73.51% | 90 / 5 | 26,836.88 / 15,864 | 15.5 / 0 | 7,300.12 / 0 |
| TLS 1.2 paused ServerHello | 11,032,454 | 2,934,084 | -73.45% | 90 / 5 | 26,836.88 / 15,864 | 15.59 / 0 | 7,312.5 / 0 |
| TLS 1.2 interrupted send | 11,092,296 | 2,984,816 | -73.09% | 90 / 5 | 26,820.81 / 15,848 | 13.38 / 0 | 3,178.75 / 0 |
| TLS 1.2 renewal, interrupted reads | 3,476,030 | 1,553,594 | -55.44% | 72 / 5 | 24,142 / 10,192 | 17.97 / 0 | 23,414.5 / 0 |
| TLS 1.2 renewal, interrupted Finished | 3,321,501 | 1,457,096 | -56.58% | 72 / 5 | 24,110 / 10,160 | 9 / 0 | 2,925.56 / 0 |
| TLS 1.3 first write | 4,656,775 | 2,192,696 | -53.28% | 118 / 7 | 31,347.81 / 16,721 | 10.59 / 0 | 6,929.75 / 0 |
| TLS 1.3 first read | 4,716,287 | 2,225,126 | -52.71% | 116 / 5 | 31,251.22 / 16,690 | 10.62 / 0 | 6,936.12 / 0 |
| TLS 1.3 paused ServerHello | 4,759,309 | 2,256,789 | -52.64% | 116 / 5 | 31,250.94 / 16,690 | 10.62 / 0 | 6,933.75 / 0 |
| TLS 1.3 interrupted protected reads | 4,855,697 | 2,285,736 | -53.46% | 116 / 5 | 31,266.91 / 9,834 | 14.5 / 0 | 15,127.31 / 0 |
| TLS 1.3 interrupted Finished | 4,874,217 | 2,292,376 | -52.26% | 116 / 5 | 31,234.84 / 9,802 | 8.47 / 0 | 2,830.62 / 0 |
| TLS 1.3 blocked Finished + read timeout | 4,756,867 | 2,308,180 | -51.75% | 116 / 5 | 31,235.19 / 9,802 | 8.44 / 0 | 2,820.38 / 0 |
| TLS 1.3 interrupted send | 4,778,680 | 2,350,022 | -51.14% | 116 / 5 | 31,235.06 / 16,674 | 8.44 / 0 | 2,819.69 / 0 |
| TLS 1.3 interrupted retry send | 4,933,783 | 2,378,036 | -51.87% | 114 / 7 | 30,377.16 / 18,280 | 17.62 / 0 | 3,563.19 / 0 |
| TLS 1.2 HTTPS | 157,670 | 148,464 | -5.98% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 143,587 | 134,581 | -6.93% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 153,307 | 145,203 | -5.48% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 133,566 | 121,627 | -8.66% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |

## Limits

These Windows x64 loopback tests cover the scripted sequences above. Arbitrary combinations of nonblocking reads, writes and flushes remain unverified. The native client now [obtains initial randomness at connection creation](2026-12-14-tls-open-entropy.md). The public TLS configuration type still differs between builds.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
```
