# TLS CertificateRequest parsing and buffer reuse

The [native parser](../../crates/deadlib-net/src/tls/client/parse.rs) checks the structure of requests for a client identity even though DeadSync has no client certificate configured. A valid optional request still gets an empty Certificate message. TLS 1.2 requires at least one certificate type. TLS 1.3 checks the request context, signature schemes, authority names and compression algorithm list. The client never compresses an empty response.

The parser checks extension lengths before reporting duplicates. It uses a 64-bit mask for common extension IDs and only initializes the full bitmap if a higher ID is followed by another extension. NewSessionTicket uses the same duplicate check.

## Behavior

The [test peer](../../tools/tls-reference/requests.rs) changes the TLS 1.2 plaintext request or the TLS 1.3 request before record encryption. The harness compares the client error kind, complete message and server-decoded alert. The successful control checks a one-byte echo.

In the first RSA run, 55 of 69 cases differed in the client or server result. The final matrix adds two cases that cross the boundary between the mask and bitmap. It covers 23 TLS 1.2 and 48 TLS 1.3 cases per read limit. All 710 comparisons matched across 16 KiB and seven-byte reads with RSA, ECDSA P-256, P-384, P-521 and Ed25519 leaf keys.

| Request | Result | Peer alert |
| --- | --- | --- |
| Empty TLS 1.2 certificate type list | IllegalEmptyList for ClientCertificateTypes | DecodeError |
| Zero-length distinguished name | IllegalEmptyValue | DecodeError |
| Odd number of signature scheme bytes | MissingData for SignatureScheme | DecodeError |
| Empty TLS 1.3 compression list | IllegalEmptyList for CertificateCompressionAlgorithms | DecodeError |
| Duplicate extension with a complete payload | DuplicateExtension with its numeric ID | IllegalParameter |
| Duplicate extension with a truncated payload | MessageTooShort | DecodeError |
| TLS 1.3 request without a compatible signature list | NoCertificateRequestSignatureSchemesInCommon | HandshakeFailure |

## Allocation growth

The [record reader](../../crates/deadlib-net/src/tls/client/wire.rs) lends the parser a complete request directly from the input buffer. It reassembles messages split across records in the existing scratch buffer. A [unit test](../../crates/deadlib-net/src/tls/client/tests.rs) checks all split positions, including inside the header, and the next message in the same record.

The 128-name workload needed two reallocations before borrowing. An instrumented development build measured 6,799 bytes of growth for TLS 1.2 and 6,807 for TLS 1.3 per handshake. Borrowing removed the copy and the second reallocation in both cases. The remaining 4,096 bytes grow the input buffer from 4 KiB to 8 KiB for the medium-sized record.

## Performance

The valid request advertises 128 CA names. The late error uses 128 short names followed by one truncated name. The two other TLS 1.2 rejections use an empty type list and an odd signature list. TLS 1.3 uses an empty compression list and a duplicate after 128 distinct high-numbered extension IDs.

The [benchmark](../../tools/tls-reference/bench.rs) runs a loopback ECDSA P-256 server on a separate thread. Each rejection measures a connection through the error response. The client checks the error kind without formatting text and the server verifies the received alert. Full and resumed controls include a one-byte echo. The 64-byte and 16 KiB controls reuse an established connection.

The Windows x64 host used an Intel Xeon E5-2696 v4. Rustls 0.23.49 with AWS-LC and the native client ran in the same release executable with optimization level 3, fat LTO and one codegen unit. Cycles are median client-thread cycles per operation. The change is the median paired ratio minus one across 96 pairs with alternating execution order. Each timed batch covers four connections or 32 established round trips.

Heap columns show **Rustls / native**. A separate instrumented build measures Rust global allocator calls on the client thread. This excludes internal C allocations. Counts, allocated bytes and positive reallocation growth are per operation. Net live and peak bytes cover each batch of 32 operations, or eight connections for cache fill after priming.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,794,379 | 2,869,578 | -73.28% |
| TLS 1.2 resumed | 3,387,488 | 1,543,085 | -54.26% |
| TLS 1.2 64 B | 132,468 | 122,827 | -6.74% |
| TLS 1.2 16 KiB | 213,495 | 169,567 | -20.69% |
| TLS 1.2 128 CA names | 10,842,861 | 2,934,742 | -73.04% |
| TLS 1.2 short final name | 3,344,055 | 1,879,661 | -43.87% |
| TLS 1.2 empty type list | 3,320,185 | 1,934,838 | -41.69% |
| TLS 1.2 odd signature list | 3,346,854 | 1,938,542 | -41.71% |
| TLS 1.3 full | 4,986,327 | 2,658,227 | -46.78% |
| TLS 1.3 resumed | 2,771,160 | 1,881,224 | -32.07% |
| TLS 1.3 64 B | 131,264 | 124,172 | -6.54% |
| TLS 1.3 16 KiB | 216,300 | 179,215 | -17.80% |
| TLS 1.3 128 CA names | 5,017,523 | 2,430,523 | -51.68% |
| TLS 1.3 short final name | 4,332,518 | 1,947,459 | -55.07% |
| TLS 1.3 empty compression list | 4,319,843 | 1,943,947 | -54.98% |
| TLS 1.3 late duplicate | 4,391,290 | 2,006,559 | -54.26% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,820.81 / 7,744 | 13.47 / 0 | 3,188.06 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,902 / 7,744 | 8.62 / 0 | 2,814.25 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,902 / 7,744 | 8.5 / 0 | 2,782.44 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.2 128 CA names | 228 / 4 | 34,504.81 / 7,744 | 20.66 / 1 | 10,289.75 / 4,096 | 0 / 0 | 21,353 / 10,624 |
| TLS 1.2 short final name | 183 / 5 | 23,497.75 / 6,608 | 13.38 / 0 | 5,830.5 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.2 empty type list | 52 / 5 | 23,250 / 6,608 | 8.5 / 0 | 2,876.19 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.2 odd signature list | 53 / 5 | 23,257.5 / 6,608 | 8.53 / 0 | 2,884.75 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.3 full | 116 / 5 | 31,234.94 / 8,651 | 8.5 / 0 | 2,822 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 5 | 30,611 / 8,689 | 15.25 / 0 | 5,591.5 / 0 | 3,762 / 0 | 17,239 / 7,392 |
| TLS 1.3 resumed | 124 / 5 | 30,611 / 8,689 | 14.94 / 0 | 5,581.25 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| TLS 1.3 128 CA names | 229 / 4 | 36,763.16 / 8,570 | 16.53 / 1 | 9,920.38 / 4,096 | 0 / 0 | 20,721 / 11,450 |
| TLS 1.3 short final name | 198 / 5 | 23,778 / 7,434 | 12.5 / 0 | 5,754.56 / 0 | 0 / 0 | 13,563 / 7,434 |
| TLS 1.3 empty compression list | 69 / 5 | 23,554 / 7,434 | 7.59 / 0 | 2,784.38 / 0 | 0 / 0 | 13,563 / 7,434 |
| TLS 1.3 late duplicate | 89 / 5 | 24,666 / 7,434 | 7.62 / 0 | 2,786.75 / 0 | 0 / 0 | 13,563 / 7,434 |

The 128-name requests used 73.04% fewer client cycles in TLS 1.2 and 51.68% fewer in TLS 1.3. A second 96-pair run with a fresh P-256 certificate measured 73.61% and 51.68% fewer cycles respectively. The native client had lower medians on all 16 timed workloads in both runs. These are whole-connection or round-trip comparisons against Rustls.

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --requests --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::client:: tls::x509::
}
```

The Windows 7 x86 and x64 test binaries ran on the Windows development host. Windows 7 runtime behavior and timing remain unverified. The [application](2026-12-13-tls-application.md) defaults to Rustls pending wider compatibility testing and independent cryptographic review.
