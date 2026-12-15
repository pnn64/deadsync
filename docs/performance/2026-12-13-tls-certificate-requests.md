# Client certificate requests

DeadSync does not configure a client identity. With an acceptable request it sends an empty certificate list. The server can continue or require a certificate. See [RFC 8446 section 4.4.2](https://www.rfc-editor.org/rfc/rfc8446.html#section-4.4.2) for the TLS 1.3 exchange.

The [native parser](../../crates/deadlib-net/src/tls/client/parse.rs) now distinguishes an empty signature list from a TLS 1.3 request with no compatible handshake signature scheme. An empty list results in the same NoSignatureSchemes error and DecodeError alert as Rustls. A TLS 1.3 list containing only excluded schemes results in NoCertificateRequestSignatureSchemesInCommon and HandshakeFailure. The [TLS 1.3 client](../../crates/deadlib-net/src/tls/client/handshake.rs) encrypts the reply under its handshake key. The TLS 1.2 client sends the corresponding plaintext alert before switching keys.

The compatibility filter excludes legacy hash and signature identifiers as Rustls 0.23.49 does. It preserves mixed lists that contain a compatible scheme. This filter applies to an incoming client certificate request. It does not change server signature verification.

## Behavior

The [test peer](../../tools/tls-reference/auth.rs) uses a real Rustls server with configurable signature schemes, authority names and client certificate requirements. Both clients see the same scenarios with reads capped at 16 KiB and at seven bytes. The harness compares the client error kind and message, the server's decoded error, and a one-byte echo on successful connections. A test fails if the client presents a certificate or signs a message.

The original client differed on 26 of 52 observations with the RSA fixture. All 52 now match for RSA, ECDSA P-256, ECDSA P-384, ECDSA P-521 and Ed25519 peers. The reproduction command runs RSA and ECDSA P-256. The remaining cases used the same release executable with additional local fixtures. The scenarios cover optional and required authentication, empty lists, legacy-only and mixed lists, unknown identifiers and a long list of authority names. TLS 1.2 filters some identifiers on the server before encoding the request.

## Performance

The [release benchmark](../../tools/tls-reference/bench.rs) used a Windows x64 host with an Intel Xeon E5-2696 v4, Rustls 0.23.49 with AWS-LC, optimization level 3, fat LTO and one codegen unit. The loopback ECDSA server ran on another thread. Timings show median client-thread cycles per operation and the median paired ratio minus one across 96 alternating pairs. Each timed batch included four connections or 32 round trips over an established connection.

The optional requests advertise one or 128 copies of a test CA name. The successful cases include a full handshake and a one-byte echo with resumption disabled. Rejection cases stop at an empty TLS 1.2 signature list or a legacy-only TLS 1.3 list. The server checks the alert in every measured rejection.

The first instrumented test with 128 names grew the native record buffer from 4 KiB to the maximum regular record size. This pushed total positive reallocation growth above Rustls. The [record reader](../../crates/deadlib-net/src/tls/client/wire.rs) now grows to 8 KiB for medium handshake records. Larger records and application reads retain the previous growth policy. A unit test checks read-ahead across both size boundaries.

Heap columns show **Rustls / native**. The instrumented build counts calls through the Rust global allocator on the client thread. Allocations internal to C libraries are outside these counters. Counts, allocation bytes and positive reallocation growth are per operation. Net live and peak bytes cover the batch of 32 operations. The two cache fill rows measure eight connections after priming a single host.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 11,246,220 | 3,286,930 | -70.71% |
| TLS 1.2 resumed | 3,905,893 | 1,963,812 | -49.91% |
| TLS 1.2 64 B | 132,266 | 122,021 | -7.42% |
| TLS 1.2 16 KiB | 209,341 | 167,492 | -21.18% |
| TLS 1.2, one CA name | 11,265,233 | 3,246,433 | -71.34% |
| TLS 1.2, 128 CA names | 12,840,695 | 4,235,171 | -66.17% |
| TLS 1.2, reject request | 3,030,005 | 1,691,247 | -43.98% |
| TLS 1.3 full | 4,552,567 | 2,196,070 | -52.07% |
| TLS 1.3 resumed | 2,628,128 | 1,721,237 | -34.51% |
| TLS 1.3 64 B | 131,182 | 122,124 | -7.48% |
| TLS 1.3 16 KiB | 220,087 | 181,547 | -17.20% |
| TLS 1.3, one CA name | 4,892,929 | 2,385,361 | -51.03% |
| TLS 1.3, 128 CA names | 5,120,002 | 2,505,565 | -50.55% |
| TLS 1.3, reject request | 4,283,542 | 1,936,237 | -54.80% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,818.94 / 7,760 | 13.56 / 0 | 3,207.56 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,900 / 7,760 | 8.25 / 0 | 2,762.25 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,900 / 7,760 | 8.5 / 0 | 2,793.06 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.2, one CA name | 101 / 4 | 28,026.5 / 7,760 | 13.5 / 0 | 3,206.62 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2, 128 CA names | 228 / 4 | 34,502.94 / 7,760 | 20.56 / 2 | 10,287.19 / 6,801 | 0 / 0 | 21,352 / 13,329 |
| TLS 1.2, reject request | 53 / 5 | 23,256.88 / 6,592 | 8.41 / 0 | 2,860.62 / 0 | 0 / 0 | 12,443 / 6,592 |
| TLS 1.3 full | 116 / 5 | 31,232.09 / 8,667 | 8.47 / 0 | 2,821.25 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 5 | 30,608 / 8,705 | 15.5 / 0 | 5,649 / 0 | 3,756 / 0 | 17,233 / 7,392 |
| TLS 1.3 resumed | 124 / 5 | 30,608 / 8,705 | 15.19 / 0 | 5,633.38 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| TLS 1.3, one CA name | 102 / 4 | 30,285.03 / 8,586 | 9.53 / 0 | 2,834.25 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3, 128 CA names | 229 / 4 | 36,761.94 / 8,586 | 16.5 / 2 | 9,897.12 / 6,809 | 0 / 0 | 20,721 / 14,163 |
| TLS 1.3, reject request | 72 / 5 | 24,053 / 7,418 | 7.34 / 0 | 2,762.44 / 0 | 0 / 0 | 13,563 / 7,418 |

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --auth --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::client::
}
```

The Windows 7 x86 and x64 test binaries ran on the Windows development host. Windows 7 runtime behavior and timing remain unverified. The [application](2026-12-13-tls-application.md) still defaults to Rustls. Broader interoperability testing and independent cryptographic review remain open.
