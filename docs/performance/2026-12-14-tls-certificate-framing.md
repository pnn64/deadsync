# TLS certificate lists and stapled status responses

The [native parser](../../crates/deadlib-net/src/tls/client/parse.rs) now checks the entire certificate list before checking the request context or parsing the leaf as X.509. A malformed second certificate can therefore determine the error even when the first certificate contains invalid DER. The parser borrows the certificate and status bytes. It retains up to six intermediate certificate references inline and uses a vector for longer chains.

[ TLS 1.2](../../crates/deadlib-net/src/tls/client/tls12.rs) carries a stapled status response in a separate CertificateStatus handshake message. [TLS 1.3](../../crates/deadlib-net/src/tls/client/handshake.rs) carries it in a certificate entry extension. Both paths check the status type and require a nonempty response that consumes its container exactly. Only status_request is permitted in a TLS 1.3 certificate entry, so a single flag detects duplicates without initializing an 8 KiB bitmap.

## Behavior

The [comparison harness](../../tools/tls-reference/certwire.rs) checks the error kind, complete message and server-decoded alert against Rustls 0.23.49. The [local server](../../tools/tls-reference/flight.rs) rewrites a TLS 1.2 plaintext handshake or changes a TLS 1.3 message before encryption. The successful control uses a normal signed handshake with a two-byte placeholder response and checks a one-byte echo. These tests cover the TLS framing of opaque OCSP bytes. They do not establish revocation status.

| Peer input | Result | Alert |
| --- | --- | --- |
| Empty certificate list | peer sent no certificates | None |
| Declared list length above 65,536 bytes | CertificatePayloadTooLarge | DecodeError |
| List declares 65,536 bytes with no contents | MessageTooShort | DecodeError |
| Truncated field, invalid status type, empty response or trailing bytes | Field-specific decoding error | DecodeError |
| Well-framed nonempty TLS 1.3 certificate context | InvalidCertRequest | DecodeError |
| Unknown certificate entry extension | UnknownCertificateExtension | DecodeError |
| Duplicate status_request extension | DuplicateExtension(5) | IllegalParameter |
| Empty leaf DER with valid framing | BadEncoding | BadCertificate |

In the first RSA run, 54 of 60 comparisons differed in the error or alert. The final matrix covers 26 TLS 1.2 and 45 TLS 1.3 cases per read limit, including long lists and combinations of malformed fields. All 710 comparisons matched across 16 KiB and seven-byte reads with RSA, ECDSA P-256, P-384, P-521 and Ed25519 leaf keys. Separate streamed handshake checks passed for ML-DSA-44, ML-DSA-65 and ML-DSA-87.

## Performance

The additional workloads are a full handshake with a stapled response and three rejected handshakes. The rejection cases declare a 65,537-byte list, a certificate one byte longer than the available contents, or a status response with only one of two declared bytes. The last case uses the real leaf certificate.

The [benchmark](../../tools/tls-reference/bench.rs) runs a loopback ECDSA P-256 server on a separate thread. Each rejection measures a connection through the error response. The client checks the error kind without formatting text and the server verifies the received alert. Full and resumed controls include a one-byte echo. The 64-byte and 16 KiB controls reuse an established connection.

The Windows x64 host used an Intel Xeon E5-2696 v4. Rustls 0.23.49 with AWS-LC and the native client ran in the same release executable with optimization level 3, fat LTO and one codegen unit. Cycles are median client-thread cycles per operation. The change is the median paired ratio minus one across 96 pairs with alternating execution order. Each timed batch covers four connections or 32 established round trips.

Heap columns show **Rustls / native**. A separate instrumented build measures Rust global allocator calls on the client thread. This excludes internal C allocations. Counts, allocated bytes and positive reallocation growth are per operation. Net live and peak bytes cover each batch of 32 operations, or eight connections for cache fill after priming.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,671,103 | 2,771,928 | -74.00% |
| TLS 1.2 resumed | 3,302,295 | 1,517,486 | -54.43% |
| TLS 1.2 64 B | 136,954 | 126,651 | -7.19% |
| TLS 1.2 16 KiB | 223,218 | 176,193 | -20.73% |
| TLS 1.2 stapled OCSP | 10,562,806 | 2,790,202 | -73.44% |
| TLS 1.2 oversized list | 3,209,337 | 1,453,118 | -54.74% |
| TLS 1.2 short certificate | 3,266,544 | 1,497,237 | -54.11% |
| TLS 1.2 short status | 3,362,657 | 1,799,022 | -47.15% |
| TLS 1.3 full | 5,036,071 | 2,668,653 | -46.68% |
| TLS 1.3 resumed | 2,954,278 | 1,995,090 | -32.99% |
| TLS 1.3 64 B | 132,060 | 123,400 | -6.65% |
| TLS 1.3 16 KiB | 224,175 | 185,930 | -17.01% |
| TLS 1.3 stapled OCSP | 5,065,923 | 2,743,969 | -46.15% |
| TLS 1.3 oversized list | 4,386,461 | 1,991,414 | -54.10% |
| TLS 1.3 short certificate | 4,385,363 | 2,029,552 | -54.31% |
| TLS 1.3 short status | 4,456,810 | 2,079,433 | -53.31% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,819.62 / 7,744 | 13.53 / 0 | 3,203.25 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,900 / 7,744 | 8.62 / 0 | 2,795.75 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,900 / 7,744 | 8.5 / 0 | 2,798.69 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.2 stapled OCSP | 94 / 4 | 27,973.38 / 7,744 | 13.66 / 0 | 3,214.38 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 oversized list | 42 / 5 | 20,615 / 6,608 | 7.59 / 0 | 2,799.38 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.2 short certificate | 42 / 5 | 20,615 / 6,608 | 7.5 / 0 | 2,785.38 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.2 short status | 46 / 5 | 21,921 / 6,608 | 7.38 / 0 | 2,768.38 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.3 full | 116 / 5 | 31,232.12 / 8,651 | 8.53 / 0 | 2,823.31 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 5 | 30,608 / 8,689 | 14.75 / 0 | 5,606 / 0 | 3,756 / 0 | 17,233 / 7,392 |
| TLS 1.3 resumed | 124 / 5 | 30,608 / 8,689 | 15.38 / 0 | 5,640 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| TLS 1.3 stapled OCSP | 119 / 5 | 31,238.03 / 8,651 | 8.47 / 0 | 2,819.44 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 oversized list | 68 / 5 | 23,538 / 7,434 | 7.5 / 0 | 2,785.12 / 0 | 0 / 0 | 13,563 / 7,434 |
| TLS 1.3 short certificate | 68 / 5 | 23,538 / 7,434 | 7.62 / 0 | 2,787.25 / 0 | 0 / 0 | 13,563 / 7,434 |
| TLS 1.3 short status | 68 / 5 | 23,538 / 7,434 | 7.44 / 0 | 2,772.31 / 0 | 0 / 0 | 13,563 / 7,434 |

A second run with a fresh P-256 certificate repeated all 96 pairs per workload. The native client used 72.94% fewer cycles on successful TLS 1.2 handshakes with stapled status and 46.60% fewer for TLS 1.3. Rejections used 47.19% to 60.98% fewer cycles. In both runs the native client had lower medians on all 16 timed workloads. The comparison measures each complete connection or round trip, including work outside the certificate parser.

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --certwire --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::client:: tls::x509::
}
```

The Windows 7 x86 and x64 test binaries ran on the Windows development host. Windows 7 runtime behavior and timing remain unverified. The [application](2026-12-13-tls-application.md) defaults to Rustls pending wider compatibility testing and independent cryptographic review.
