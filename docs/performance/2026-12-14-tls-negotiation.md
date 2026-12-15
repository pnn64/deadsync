# TLS 1.2 and 1.3 ServerHello negotiation

The [native parser](../../crates/deadlib-net/src/tls/hello/server.rs) used the cipher suite to decide which fields to decode. A mismatched suite and version could lead to a generic error with no alert. The parser now decodes the ordinary ServerHello once for both protocols. It validates the advertised version, compression, extensions and cipher suite before accepting the negotiated key share or session.

The [client](../../crates/deadlib-net/src/tls/client/handshake.rs) now distinguishes an empty cache from disabled resumption. With resumption disabled, the encoder omits the TLS 1.2 session ticket extension and the client rejects an unsolicited ticket acknowledgement. Both modes reject a TLS 1.2 server that echoes a fresh compatibility session ID or sends the TLS 1.3 downgrade marker.

## Behavior

The [scripted comparison](../../tools/tls-reference/keyshare13/negotiation.rs) checked 147 inputs with both resumption settings and two read limits (16 KiB and seven bytes). All 588 comparisons matched Rustls 0.23.49 on the outgoing ticket extension, I/O error kind, diagnostic text, rejection point and fatal alert bytes. These cases use an in-memory peer and stop before certificate exchange. Running them under each certificate fixture repeats the same cases.

| Inputs | Count | Coverage |
| --- | ---: | --- |
| Truncated ServerHello | 78 | Every shorter body length, with the TLS record and handshake lengths adjusted to match |
| Other replies | 69 | Downgrade and session ID checks, compression, version and suite mismatches, extension framing, EC point formats, unrequested and misplaced extensions, duplicate IDs and competing errors |

For the offered supported groups, signature algorithms and PSK exchange modes, Rustls treats a ServerHello response as opaque. The native parser now ignores the payload of those three acknowledgements and still validates the selected share. The comparison checks each with a missing share and an invalid share. Unsolicited extensions are rejected after the rest of the extension list has been decoded.

The [shared extension reader](../../crates/deadlib-net/src/tls/hello/server.rs) tracks IDs below 64 and one larger ID directly. A second distinct high ID followed by more fields triggers an 8 KiB stack bitmap, preserving every ID already seen. A test sends 512 distinct high IDs before repeating the first. The reader also handles CertificateRequest and NewSessionTicket. The [ticket selection suite](2026-12-14-tls-selection.md) passed again for RSA and P-256. A separate run covered RSA, P-256, P-384, P-521 and Ed25519. Each fixture passed 142 request framing checks and 60 TLS 1.3 ticket comparisons, along with the key share, retry, certificate and Finished suites.

## End-to-end performance

The Windows x64 release builds used optimization level 3, fat LTO and one codegen unit. Each run compared the native client with Rustls and AWS-LC across 96 alternating pairs. Cycles are per-operation medians on the client thread. Percentage changes are medians of paired ratios minus one. The repeat used the same executable during the allocator build.

The six rejection workloads measure four attempts per sample. They include generating a ClientHello, processing the reply and returning the error. The scripted transport reuses its buffers. The eight successful controls use a loopback server on a separate thread.

| Workload | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| TLS 1.2 downgrade marker | 1,995,858 | 272,125 | -86.65% | -86.04% |
| Compatibility ID echo | 1,873,597 | 248,940 | -86.78% | -85.91% |
| Missing uncompressed format | 1,931,682 | 261,315 | -86.31% | -85.65% |
| TLS 1.2 suite with TLS 1.3 version | 1,995,118 | 277,064 | -86.33% | -85.86% |
| Cleartext SNI acknowledgement | 1,919,528 | 253,605 | -86.60% | -85.98% |
| Duplicate after 512 high IDs | 2,001,538 | 273,332 | -86.49% | -85.92% |
| TLS 1.3 full handshake | 4,739,417 | 2,291,196 | -51.44% | -52.96% |
| TLS 1.3 resumed handshake | 2,686,982 | 1,900,650 | -30.01% | -35.84% |
| TLS 1.2 full handshake | 10,064,487 | 2,765,069 | -72.82% | -72.81% |
| TLS 1.2 resumed handshake | 3,396,680 | 1,595,518 | -53.12% | -52.13% |
| TLS 1.2 echo, 64 B | 135,692 | 125,664 | -7.67% | -5.72% |
| TLS 1.2 echo, 16 KiB | 216,269 | 171,388 | -21.00% | -22.55% |
| TLS 1.3 echo, 64 B | 135,967 | 128,092 | -6.72% | -7.73% |
| TLS 1.3 echo, 16 KiB | 221,002 | 181,252 | -17.88% | -17.53% |

## Heap use

Each cell gives Rustls / native. A separate build counted Rust allocations on the client thread. Internal C allocations by AWS-LC are outside the counters. The six rejection cases each used five native allocations with no reallocations. Growth counts only increases in allocation size during reallocation. Live deltas cover the whole batch.

| Workload | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B |
| --- | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 downgrade marker | 41 / 5 | 20,255 / 6,608 | 7.31 / 0 | 2,758.38 / 0 | 0 / 0 |
| Compatibility ID echo | 41 / 5 | 20,255 / 6,608 | 7.59 / 0 | 2,795.69 / 0 | 0 / 0 |
| Missing uncompressed format | 40 / 5 | 20,183 / 6,608 | 7.62 / 0 | 2,798.06 / 0 | 0 / 0 |
| TLS 1.2 suite with TLS 1.3 version | 40 / 5 | 20,183 / 6,608 | 7.41 / 0 | 2,764.75 / 0 | 0 / 0 |
| Cleartext SNI acknowledgement | 41 / 5 | 20,255 / 6,608 | 7.31 / 0 | 2,762.31 / 0 | 0 / 0 |
| Duplicate after 512 high IDs | 121 / 5 | 23,579 / 8,326 | 7.47 / 0 | 2,770.62 / 0 | 0 / 0 |
| TLS 1.3 full handshake | 116 / 5 | 31,234.81 / 8,651 | 8.56 / 0 | 2,830.25 / 0 | 0 / 0 |
| TLS 1.3 resumed handshake | 124 / 5 | 30,611 / 8,689 | 15.19 / 0 | 5,632.50 / 0 | 0 / 0 |
| TLS 1.2 full handshake | 90 / 4 | 26,820.81 / 7,744 | 13.59 / 0 | 3,202 / 0 | 0 / 0 |
| TLS 1.2 resumed handshake | 69 / 4 | 22,902 / 7,744 | 8.41 / 0 | 2,779.94 / 0 | 0 / 0 |
| TLS 1.2 echo, 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 echo, 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |
| TLS 1.3 echo, 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 echo, 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |

## Isolated parsing

The [hello benchmark](../../tools/tls-reference/hello.rs) uses previously generated handshake bytes. The Rustls side decodes a handshake message and the native side decodes it and checks the offer. Each sample covers 2,048 parses without transport or key generation. Each allocation and growth column gives Rustls / native per operation.

| Input | Rustls cycles | Native cycles | Change | Allocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 | 471 | 136 | -71.72% | 1 / 0 | 0 / 0 |
| TLS 1.3 hybrid | 708 | 119 | -82.99% | 2 / 0 | 0 / 0 |
| TLS 1.3 X25519 | 618 | 123 | -80.13% | 2 / 0 | 0 / 0 |
| HelloRetryRequest | 438 | 106 | -74.95% | 1 / 0 | 0 / 0 |
| EncryptedExtensions | 506 | 64 | -87.00% | 2 / 0 | 0 / 0 |

The [earlier standalone prototype](2026-12-13-tls-hello.md) recorded 85, 71 and 68 cycles for TLS 1.2, hybrid and X25519 ServerHello parsing. The current native parser took 136, 119 and 123 cycles respectively. The earlier run predates integration and several rounds of validation changes, so the difference cannot be attributed to this pass alone. All three are still faster than the corresponding Rustls measurements in the current paired run.

## Validation and reproduction

The native networking crate passed 188 tests. The default and combined feature builds passed 189 each. The native online and updater libraries passed 753 tests with one live test ignored. Windows 7 x64 and x86 targets passed 99 and 95 focused tests on the development host. Actual Windows 7 execution remains unverified. Compile checks passed for Windows x86 and ARM64, Linux and macOS x64 and ARM64, and FreeBSD x64.

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The native build has no third-party TLS dependencies. These checks cover ordinary ServerHello messages. Previously documented [ticket lifetime](2026-12-13-tls-tickets.md) and [retry group](2026-12-14-tls-retry.md) differences remain.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
cargo test --locked --offline --manifest-path tools/tls-reference/Cargo.toml --target-dir target/tls-check --no-default-features --features comparison --bin tls-reference keyshare13::negotiation -- --nocapture
py tools/tls-reference/run.py --native-only --require-candidate --negotiation --pairs 96
py tools/tls-reference/run.py --hello --pairs 96
```
