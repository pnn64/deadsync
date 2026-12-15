# Server certificate checks on native TLS connections

The [native certificate reader](../../crates/deadlib-net/src/tls/client/parse.rs) keeps up to six borrowed intermediate references on the stack. For longer chains it copies the references to a vector and continues reading. An issuer can appear after irrelevant certificates. All candidates still go through the existing path search, signature checks and work limits.

The [alert handling](../../crates/deadlib-net/src/tls/client/alert.rs) now distinguishes these failures on the wire. The TLS 1.2 client sends a plaintext alert and TLS 1.3 protects the alert with the handshake write key. The certificate validity check carries the failing bound through path selection. The resulting diagnostic uses the same verification timestamp as the check. A name mismatch formats the list of presented names directly into the final diagnostic string.

| Peer certificate problem | Observed reply |
| --- | --- |
| Mismatched DNS name or IP address, malformed DER or empty DER entry | BadCertificate |
| Unknown issuer, missing intermediate or untrusted root sent by peer | UnknownCA |
| Invalid certificate signature | DecryptError |
| Certificate authority used as the server leaf | CertificateUnknown |
| Expired or not yet valid | CertificateExpired |
| Empty certificate list | No alert, client reports `peer sent no certificates` |

## Evidence

The [local peer](../../tools/tls-reference/certificates.rs) compares client results and the alert decoded by the server, or a one-byte echo on success. Each of 15 cases runs on TLS 1.2 and TLS 1.3 with reads capped at 16 KiB and at seven bytes. A time-dependent pair is retried if the verification second changed during measurement. Successful cases include a direct issuer, one intermediate and an issuer after ten unrelated entries.

The initial RSA run with 16 KiB reads found 24 differences across 30 cases. Both clients rejected the same inputs. They differed in diagnostic text or alert behavior. All 60 comparisons now match for each of RSA, ECDSA P-256, ECDSA P-384, ECDSA P-521 and Ed25519 leaf keys. The command below exercises RSA and P-256. The remaining fixtures used the same optimized executable with additional local certificates. Two more runs replaced the intermediate with a certificate lacking CA authority and with an expired CA certificate. Both matched Rustls.

## Performance

The [benchmark](../../tools/tls-reference/bench.rs) uses a loopback ECDSA P-256 server on a separate thread. Intermediate-chain connections include one echoed byte. For each rejection the client checks the error kind and the server verifies the received alert. The full and resumed controls use a directly issued leaf. The 64-byte and 16 KiB controls reuse an established connection.

The Windows x64 host used an Intel Xeon E5-2696 v4. Rustls 0.23.49 with AWS-LC and the native client ran in the same release executable with optimization level 3, fat LTO and one codegen unit. Cycles are median client-thread cycles per operation. The change is the median paired ratio minus one across 96 pairs with alternating execution order. Each timed batch covers four connections or 32 established round trips.

The intermediate connections in the table used 72.77% fewer cycles on TLS 1.2 and 44.47% fewer on TLS 1.3. A second 96-pair run with a fresh certificate measured reductions of 72.92% and 46.28%. All 16 workloads used fewer median paired cycles in both runs. The native client recorded no reallocations or net heap growth in these batches. The longer chain with ten unrelated certificates was a behavior check only.

Heap columns show **Rustls / native**. A separate instrumented build measures Rust global allocator calls on the client thread. This excludes internal C allocations. Counts, allocated bytes and positive reallocation growth are per operation. Net live and peak bytes cover each batch of 32 operations, or eight connections for cache fill after priming.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,788,672 | 2,866,670 | -73.13% |
| TLS 1.2 resumed | 3,339,528 | 1,526,294 | -54.40% |
| TLS 1.2 64 B | 133,590 | 125,931 | -5.52% |
| TLS 1.2 16 KiB | 221,921 | 172,791 | -22.04% |
| TLS 1.2 intermediate | 10,921,086 | 2,944,181 | -72.77% |
| TLS 1.2 unknown issuer | 3,237,241 | 1,400,931 | -56.65% |
| TLS 1.2 wrong name | 3,430,319 | 1,647,759 | -51.77% |
| TLS 1.2 expired | 3,323,532 | 1,552,688 | -53.18% |
| TLS 1.3 full | 5,068,227 | 2,645,935 | -48.19% |
| TLS 1.3 resumed | 2,907,881 | 1,942,630 | -33.21% |
| TLS 1.3 64 B | 130,651 | 121,727 | -7.24% |
| TLS 1.3 16 KiB | 224,631 | 186,661 | -16.67% |
| TLS 1.3 intermediate | 5,168,238 | 2,876,081 | -44.47% |
| TLS 1.3 unknown issuer | 4,375,842 | 1,967,900 | -55.22% |
| TLS 1.3 wrong name | 4,659,793 | 2,180,238 | -53.11% |
| TLS 1.3 expired | 4,393,622 | 1,986,941 | -54.69% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,822.69 / 7,744 | 13.66 / 0 | 3,214.81 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,904 / 7,744 | 8.62 / 0 | 2,787 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,904 / 7,744 | 8.41 / 0 | 2,775.62 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.2 intermediate | 92 / 4 | 27,623.06 / 7,744 | 13.53 / 0 | 3,194.88 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 unknown issuer | 53 / 5 | 23,779.12 / 6,600 | 8.53 / 0 | 2,885.38 / 0 | 0 / 0 | 12,443 / 6,600 |
| TLS 1.2 wrong name | 65 / 6 | 24,105.06 / 6,804 | 11.66 / 0 | 2,930.69 / 0 | 0 / 0 | 12,445 / 6,804 |
| TLS 1.2 expired | 53 / 5 | 23,778.25 / 6,600 | 8.59 / 0 | 2,873.62 / 0 | 0 / 0 | 12,443 / 6,600 |
| TLS 1.3 full | 116 / 5 | 31,237.94 / 8,651 | 8.53 / 0 | 2,826.75 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 5 | 30,614 / 8,689 | 15 / 0 | 5,605.5 / 0 | 3,768 / 0 | 17,245 / 7,392 |
| TLS 1.3 resumed | 124 / 5 | 30,614 / 8,689 | 15 / 0 | 5,606.75 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| TLS 1.3 intermediate | 119 / 5 | 32,450.16 / 8,651 | 8.5 / 0 | 2,821.44 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 unknown issuer | 74 / 5 | 25,637.28 / 7,426 | 7.5 / 0 | 2,781.5 / 0 | 0 / 0 | 13,563 / 7,426 |
| TLS 1.3 wrong name | 86 / 6 | 25,962.97 / 7,630 | 10.5 / 0 | 2,821.75 / 0 | 0 / 0 | 13,565 / 7,630 |
| TLS 1.3 expired | 74 / 5 | 25,636.03 / 7,426 | 7.62 / 0 | 2,808.12 / 0 | 0 / 0 | 13,563 / 7,426 |

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --certificates --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::client:: tls::x509::
}
```

The Windows 7 x86 and x64 test binaries ran on the Windows development host. Windows 7 runtime behavior and timing remain unverified. These cases cover specific certificate failures. Other X.509 errors can still fall back to generic diagnostics. The [application](2026-12-13-tls-application.md) defaults to Rustls pending wider compatibility testing and independent cryptographic review.
