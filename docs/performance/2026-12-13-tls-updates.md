# TLS key updates and renegotiation

The [native stream](../../crates/deadlib-net/src/tls/client/stream.rs) now queues a requested TLS 1.3 key-update reply until the next outbound record. A read or flush alone does not send the notification. Every valid update advances the read key. Multiple requests before the next write share one reply. The client seals the reply under the old key, switches its write key, and sends the reply ahead of application data or a fatal alert. If the socket accepts a partial write, retries continue with the remaining ciphertext.

The reference for key changes is [RFC 8446 section 4.6.3](https://www.rfc-editor.org/rfc/rfc8446.html#section-4.6.3). The 32-update limit between application records and the exact error text follow Rustls 0.23.49. For TLS 1.2 the client rejects renegotiation with a warning on the first HelloRequest and fails on a second request. See [RFC 5246 section 7.4.1.1](https://www.rfc-editor.org/rfc/rfc5246.html#section-7.4.1.1) for HelloRequest.

## Comparison with Rustls

The [local TLS 1.3 peer](../../tools/tls-reference/updates.rs) changed traffic keys 1, 2, 32, 32, 1 and 0 times on successive round trips. Both clients sent zero bytes during the read and flush. Their next one-byte write produced a 27-byte notification followed by a 23-byte application record when requested, or just the application record otherwise. The peer verified the data with its updated keys. On a separate connection both clients rejected 33 consecutive requests.

The [scripted peer](../../tools/tls-reference/alerts.rs) also compared five encrypted TLS 1.2 HelloRequest cases and six encrypted TLS 1.3 KeyUpdate cases, including fragmented messages, messages sharing a record, invalid request values and incorrect lengths. It checked the application result or error and decrypted the response alert. Both RSA and ECDSA fixture runs passed all 13 new scenarios plus the [existing alert matrix](2026-12-13-tls-alerts.md). Unit tests cover one-way updates, a queued notification followed by a fatal alert, and six partial-write boundaries.

## Performance

Windows x64, Intel Xeon E5-2696 v4, Rustls 0.23.49 with AWS-LC, release optimization level 3, fat LTO and one codegen unit. Each timing shows median client-thread cycles per operation and the median paired ratio minus one across 96 alternating pairs. The local ECDSA server ran on another thread. Full and resumed workloads use four connections per timed batch with a one-byte round trip. Established workloads use 32 round trips per batch. For the last three rows the TLS 1.3 server requests one or four updates before every echo. Warmup leaves one reply pending so each measured operation sends a reply and processes new requests. All eleven workloads had lower paired median cycles for the native client in both halves of the run.

Heap columns show **Rustls / native**. A separate instrumented build measures 32 operations per batch and eight connections during session cache fill. Counts, allocation bytes and positive reallocation growth are per operation. Net live and peak bytes cover the batch. The fixed 27-byte reply buffer is part of the stream. Compared with the prior [alert run](2026-12-13-tls-alerts.md), bytes allocated per native full handshake changed by +32 bytes for TLS 1.3 and +32 bytes for TLS 1.2.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,437,856 | 2,716,148 | -73.72% |
| TLS 1.2 resumed | 3,349,680 | 1,507,307 | -55.08% |
| TLS 1.2 64 B | 132,431 | 122,968 | -6.35% |
| TLS 1.2 16 KiB | 226,833 | 177,298 | -21.64% |
| TLS 1.3 full | 4,641,821 | 2,263,566 | -51.39% |
| TLS 1.3 resumed | 2,665,032 | 1,757,290 | -34.64% |
| TLS 1.3 64 B | 135,634 | 126,168 | -7.05% |
| TLS 1.3 16 KiB | 219,006 | 179,781 | -17.52% |
| 1 update, 64 B | 182,775 | 156,884 | -13.56% |
| 1 update, 16 KiB | 267,063 | 240,593 | -9.99% |
| 4 updates, 64 B | 220,419 | 183,564 | -16.36% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,823.12 / 7,760 | 13.38 / 0 | 3,182.81 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,904 / 7,760 | 8.5 / 0 | 2,786 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,904 / 7,760 | 8.56 / 0 | 2,804.12 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.3 full | 116 / 5 | 31,238.09 / 8,667 | 8.66 / 0 | 2,846.19 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 7 | 30,614 / 8,769 | 15.25 / 0 | 5,661.5 / 0 | 3,768 / 192 | 17,245 / 7,584 |
| TLS 1.3 resumed | 124 / 7 | 30,614 / 8,769 | 15.06 / 0 | 5,621.5 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| 1 update, 64 B | 15 / 0 | 641 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 136 / 0 |
| 1 update, 16 KiB | 15 / 0 | 33,281 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| 4 updates, 64 B | 30 / 0 | 1,313 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 136 / 0 |

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --updates --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
```

These comparisons cover the scenarios above on the Windows x64 host. The [application](2026-12-13-tls-application.md) still defaults to Rustls. Broader interoperability testing and independent cryptographic review remain open.
