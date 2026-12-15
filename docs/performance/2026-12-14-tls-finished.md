# Server Finished verification

The client already rejected an incorrect server Finished message. In the first 24 comparisons it reported a local error and sent no alert. Rustls returned `InvalidData` with the message `cannot decrypt peer's message` and sent a fatal `DecryptError` (51) in every case.

The [alert mapping](../../crates/deadlib-net/src/tls/client/alert.rs) now distinguishes an incorrect Finished from a failed record authentication tag. The latter uses `BadRecordMac` (20) and can invalidate a TLS 1.2 session. Verification still uses the existing transcript and comparison code. Both clients reject the connection before application traffic.

## Behavior

The [test peer](../../tools/tls-reference/flight.rs) substitutes verification bytes before encrypting the server's outbound handshake record. The record remains authentic. The [comparison](../../tools/tls-reference/finished.rs) checks the client error kind and full text, server-decoded alert, handshake kind and whether the next connection resumes successfully. It also checks the one-byte echo on successful connections.

| Failed handshake | How the client sends the alert | Next connection |
| --- | --- | --- |
| [TLS 1.2](../../crates/deadlib-net/src/tls/client/tls12.rs) full | Protected with the client write key already in use | Full |
| TLS 1.2 resumed | Plaintext before the client switches its write key | Resumes the previously authenticated session |
| [TLS 1.3](../../crates/deadlib-net/src/tls/client/handshake.rs) full | Protected with the client handshake key | Full |
| TLS 1.3 resumed | Protected with the client handshake key | Full after consuming the only ticket |

Each certificate covers both protocol versions, AES-128-GCM, AES-256-GCM and ChaCha20-Poly1305, full and resumed handshakes, and reads limited to 16 KiB or seven bytes. The four messages contain zeroes at the expected length, an empty body, one byte too few or one byte too many. The expected lengths are 12 bytes for TLS 1.2, 32 for TLS 1.3 with SHA-256 and 48 for TLS 1.3 with SHA-384.

All 480 comparisons matched with RSA, ECDSA P-256, P-384, P-521 and Ed25519 leaf keys. Separate streamed handshake checks also passed for ML-DSA-44, ML-DSA-65 and ML-DSA-87.

## Performance

The rejection measurements cover full handshakes with incorrect verification bytes at the expected length for each cipher and one short AES-256-GCM message per version. The resumption timing is a successful control. Failed resumptions are covered by the behavior checks only.

The [benchmark](../../tools/tls-reference/bench.rs) runs a loopback ECDSA P-256 server on a separate thread. Each rejection measures a connection through the error response. The client checks the error kind without formatting text and the server verifies the received alert. Full and resumed controls include a one-byte echo. The 64-byte and 16 KiB controls reuse an established connection.

The Windows x64 host used an Intel Xeon E5-2696 v4. Rustls 0.23.49 with AWS-LC and the native client ran in the same release executable with optimization level 3, fat LTO and one codegen unit. Cycles are median client-thread cycles per operation. The change is the median paired ratio minus one across 96 pairs with alternating execution order. Each timed batch covers four connections or 32 established round trips.

Heap columns show **Rustls / native**. A separate instrumented build measures Rust global allocator calls on the client thread. This excludes internal C allocations. Counts, allocated bytes and positive reallocation growth are per operation. Net live and peak bytes cover each batch of 32 operations, or eight connections for cache fill after priming.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,834,904 | 2,908,128 | -73.14% |
| TLS 1.2 resumed | 3,356,018 | 1,533,619 | -54.62% |
| TLS 1.2 64 B | 136,526 | 126,583 | -7.22% |
| TLS 1.2 16 KiB | 226,905 | 178,896 | -21.16% |
| TLS 1.2 AES-128 rejection | 10,921,442 | 2,884,202 | -73.37% |
| TLS 1.2 AES-256 rejection | 10,533,146 | 2,818,106 | -73.29% |
| TLS 1.2 ChaCha20 rejection | 10,596,280 | 2,865,600 | -72.94% |
| TLS 1.2 short AES-256 rejection | 11,298,406 | 3,204,234 | -71.45% |
| TLS 1.3 full | 4,913,425 | 2,635,810 | -46.83% |
| TLS 1.3 resumed | 2,827,928 | 1,933,493 | -31.93% |
| TLS 1.3 64 B | 131,710 | 122,553 | -7.02% |
| TLS 1.3 16 KiB | 219,510 | 180,240 | -17.56% |
| TLS 1.3 AES-128 rejection | 4,745,261 | 2,296,903 | -51.43% |
| TLS 1.3 AES-256 rejection | 4,727,810 | 2,329,636 | -50.88% |
| TLS 1.3 ChaCha20 rejection | 4,678,368 | 2,310,402 | -51.22% |
| TLS 1.3 short AES-256 rejection | 4,702,897 | 2,304,284 | -51.27% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,822.94 / 7,744 | 13.59 / 0 | 3,214.38 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,904 / 7,744 | 8.62 / 0 | 2,810.75 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,904 / 7,744 | 8.44 / 0 | 2,791.19 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.2 AES-128 rejection | 84 / 5 | 26,049.5 / 6,608 | 13.59 / 0 | 3,209.31 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.2 AES-256 rejection | 84 / 5 | 26,114.31 / 6,608 | 13.53 / 0 | 3,211.25 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.2 ChaCha20 rejection | 84 / 5 | 26,105.75 / 6,608 | 13.44 / 0 | 3,190.5 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.2 short AES-256 rejection | 84 / 5 | 26,114.31 / 6,608 | 13.59 / 0 | 3,206.56 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.3 full | 116 / 5 | 31,237.94 / 8,651 | 8.56 / 0 | 2,832.75 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 5 | 30,614 / 8,689 | 14.75 / 0 | 5,579.5 / 0 | 3,768 / 0 | 17,245 / 7,392 |
| TLS 1.3 resumed | 124 / 5 | 30,614 / 8,689 | 14.94 / 0 | 5,597.75 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| TLS 1.3 AES-128 rejection | 78 / 5 | 27,252.88 / 7,434 | 7.47 / 0 | 2,771.69 / 0 | 0 / 0 | 13,563 / 7,434 |
| TLS 1.3 AES-256 rejection | 78 / 5 | 27,380.84 / 7,434 | 7.5 / 0 | 2,776 / 0 | 0 / 0 | 13,563 / 7,434 |
| TLS 1.3 ChaCha20 rejection | 78 / 5 | 27,237.12 / 7,434 | 7.44 / 0 | 2,762.88 / 0 | 0 / 0 | 13,563 / 7,434 |
| TLS 1.3 short AES-256 rejection | 78 / 5 | 27,381.06 / 7,434 | 7.5 / 0 | 2,780.94 / 0 | 0 / 0 | 13,563 / 7,434 |

A second run with a fresh P-256 certificate repeated all 96 pairs per workload. The native client used 72.42% to 73.57% fewer cycles for TLS 1.2 rejections and 51.25% to 52.75% fewer for TLS 1.3 rejections. Across both runs it used fewer cycles in every rejection pair and had a lower median on all eight successful workloads. The comparisons measure the entire native connection against Rustls. They do not isolate the cost of emitting the new alert.

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --finished --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::client:: tls::x509::
}
```

The Windows 7 x86 and x64 test binaries ran on the Windows development host. Windows 7 runtime behavior and timing remain unverified. The [application](2026-12-13-tls-application.md) defaults to Rustls pending wider compatibility testing and independent cryptographic review.
