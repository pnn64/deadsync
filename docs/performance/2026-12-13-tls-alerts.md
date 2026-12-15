# Native TLS alert handling

The [native client](../../crates/deadlib-net/src/tls/client/alert.rs) now distinguishes warnings, fatal alerts and authenticated shutdown. The connection keeps one warning count across fragmented reads and key changes. The fifth warning fails. A close notification only ends the stream after authentication. The client sends an alert for a malformed payload, invalid level or disallowed TLS 1.3 warning. If writing that reply fails, the caller still gets the original protocol error.

The protocol references are [RFC 5246 section 7.2](https://www.rfc-editor.org/rfc/rfc5246.html#section-7.2) and [RFC 8446 section 6](https://www.rfc-editor.org/rfc/rfc8446.html#section-6). The warning limit, diagnostic strings and exact response choices follow the pinned Rustls client.

## Behavior

The [local comparison suite](../../tools/tls-reference/alerts.rs) ran 51 scripts before ServerHello and 15 encrypted scripts for each of TLS 1.2 and TLS 1.3. It ran the matrix with both RSA and ECDSA fixtures, for 162 passing comparisons. Initial scripts use an in-memory transport. Each encrypted script uses a new local Rustls server and a disposable ChaCha20-Poly1305 session. The fixture takes ownership of that session's traffic keys after negotiation and uses the next unused sequence numbers to send the test records and authenticate replies. No test keys enter the application.

The checks compare the I/O error kind and message, any alert sent back to the peer, and whether the client delivers the following byte or returns persistent EOF. Cases include unknown codes, malformed payloads, a warning interrupting a fragmented handshake, repeated warnings and invalid shutdown levels. Unit tests cover partial reads, failed writes and key boundaries. A separate debug test compares warning logs.

## Measurement

Windows x64, Intel Xeon E5-2696 v4, Rustls 0.23.49 with AWS-LC, release optimization level 3, fat LTO and one codegen unit. Each timing reports median client-thread cycles per operation over 96 alternating pairs. The percentage is the median of the paired native-to-Rustls ratios minus one. Both halves of each run had lower paired medians for the native client.

Heap tables show **Rustls / native**. The instrumented build counts Rust heap calls and bytes on the client thread separately from timing. Allocation counts, bytes, reallocation counts and positive reallocation growth are per operation. Net live and peak bytes cover the batch. Cache fill is reported separately from steady state.

### Rejected connections

Each batch includes four attempts with reusable client configurations. Each attempt creates a connection, generates and writes the ClientHello, handles a scripted response and formats the error. These numbers include key generation. They cannot isolate the cost of parsing two alert bytes.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| Fatal | 2,041,405 | 300,358 | -85.88% |
| Warning then fatal | 2,039,045 | 301,648 | -85.72% |
| Fifth warning | 2,027,796 | 299,261 | -85.05% |
| Malformed | 2,022,254 | 297,916 | -85.14% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fatal | 36 / 5 | 19,186 / 6,222 | 8.5 / 1 | 2,809 / 22 | 0 / 0 | 11,435 / 6,200 |
| Warning then fatal | 36 / 5 | 19,186 / 6,222 | 8.75 / 1 | 2,825 / 22 | 0 / 0 | 11,435 / 6,200 |
| Fifth warning | 36 / 6 | 19,181 / 6,298 | 8.5 / 0 | 2,815 / 0 | 0 / 0 | 11,435 / 6,253 |
| Malformed | 38 / 5 | 19,212 / 6,264 | 8.5 / 0 | 2,813.5 / 0 | 0 / 0 | 11,450 / 6,200 |

### Successful connections

The same release binaries also ran against the ECDSA loopback peer. Each timed batch included four connections with a one-byte round trip or 32 round trips on an established connection. Heap batches used 32 operations and eight connections for cache fill.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 15,742,979 | 4,701,717 | -71.16% |
| TLS 1.2 resumed | 5,067,898 | 2,031,362 | -59.11% |
| TLS 1.2 64 B | 178,858 | 166,432 | -6.61% |
| TLS 1.2 16 KiB | 286,081 | 224,850 | -21.84% |
| TLS 1.3 full | 4,795,499 | 2,368,076 | -50.92% |
| TLS 1.3 resumed | 2,666,349 | 1,752,132 | -34.83% |
| TLS 1.3 64 B | 134,893 | 125,609 | -7.54% |
| TLS 1.3 16 KiB | 223,468 | 181,839 | -18.66% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,820.81 / 7,728 | 13.56 / 0 | 3,199.25 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,902 / 7,728 | 8.5 / 0 | 2,781.5 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,902 / 7,728 | 8.5 / 0 | 2,786.81 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.3 full | 116 / 5 | 31,234.97 / 8,635 | 8.59 / 0 | 2,829.81 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 7 | 30,611 / 8,737 | 15 / 0 | 5,610.5 / 0 | 3,762 / 192 | 17,239 / 7,584 |
| TLS 1.3 resumed | 124 / 7 | 30,611 / 8,737 | 15.06 / 0 | 5,606.38 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --alerts --pairs 96
py tools/tls-reference/run.py --native-only --require-candidate --pairs 96
cargo test --locked --offline --manifest-path tools/tls-reference/Cargo.toml --target-dir target/tls-check --no-default-features --features comparison --bin tls-reference warning_logs_match_reference
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
```

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The checks cover the alert cases above on the host. Cross-compilation checks for Windows 7 and ARM64 do not measure performance or verify runtime behavior on those systems. Full interoperability and independent cryptographic review remain open.
