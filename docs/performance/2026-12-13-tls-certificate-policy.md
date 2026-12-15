# Certificate purposes and issuer constraints

The [native verifier](../../crates/deadlib-net/src/tls/x509/validity.rs) distinguishes absent, empty and incompatible extended key usage (EKU) extensions. The [path search](../../crates/deadlib-net/src/tls/x509/path.rs) records the certificate's original position with a purpose rejection. This matters when several candidates have the same issuer name. The client can try a valid alternative without allocating an error message for the failed candidate.

If no path succeeds and the selected error concerns purpose, the [client](../../crates/deadlib-net/src/tls/client/parse.rs) copies the corresponding EKU list once and formats it on demand. The error preserves order and duplicates. Numeric identifiers in the message follow the observed WebPKI 0.103.17 formatting, including its eight-bit shifts for multi-byte components. This compatibility rule applies only to diagnostic text. The trust decision compares encoded identifiers directly.

## Behavior

The [comparison harness](../../tools/tls-reference/certificates.rs) uses [locally issued certificates](../../tools/tls-reference/run.py). Each of the 22 scenarios runs over TLS 1.2 and TLS 1.3 with reads capped at 16 KiB and seven bytes. The harness checks the expected outcome, exact error kind and text, and the server's decoded alert or a one-byte echo.

| Scenario | Rustls and native result |
| --- | --- |
| Absent EKU, server authentication after other purposes, unknown noncritical extension | Accepted |
| Client-only EKU, anyExtendedKeyUsage alone, unrelated or repeated purposes on leaf or issuer | UnsupportedCertificate |
| Empty EKU, unknown critical extension, issuer without CA authority | CertificateUnknown |
| DNS and IP addresses allowed by the issuer | Accepted |
| Name outside the permitted DNS subtree, excluded DNS name or IP network, excess path length | CertificateUnknown |
| Client-only issuer followed by a valid issuer | Accepted |
| Name or role failure followed by a purpose failure | UnsupportedCertificate with the second issuer's purposes |

The initial RSA run found 32 mismatches in 44 comparisons. All accept and reject decisions agreed. Differences concerned alerts and diagnostics. With the changes, all 88 checks per fixture passed for RSA, ECDSA P-256, ECDSA P-384, ECDSA P-521 and Ed25519 leaf keys. The command below exercises RSA and P-256. The remaining fixtures used the same release executable and additional local certificates. A separate multi-host run added `*.cache.test` to the leaf. Rustls rejected this certificate when the issuer permitted only `localhost` for DNS. After adding `.cache.test` to the issuer's permitted DNS subtrees, all policy and host checks passed with the three additional key types.

## Performance

The [benchmark](../../tools/tls-reference/bench.rs) uses a loopback ECDSA P-256 server on a separate thread. Successful policy cases include a full handshake and a one-byte echo through a name-constrained issuer or a valid alternative issuer. Rejected cases exercise multiple non-server purposes and a name outside the permitted DNS subtree. The server verifies each rejection alert. The full and resumed controls use a directly issued leaf. The 64-byte and 16 KiB controls reuse an established connection.

The Windows x64 host used an Intel Xeon E5-2696 v4. Rustls 0.23.49 with AWS-LC and the native client ran in the same release executable with optimization level 3, fat LTO and one codegen unit. Cycles are median client-thread cycles per operation. The change is the median paired ratio minus one across 96 pairs with alternating execution order. Each timed batch covers four connections or 32 established round trips.

The eight policy cases used 44.78% to 71.91% fewer median paired cycles in the table below. A second 96-pair run with fresh certificates measured reductions of 49.89% to 71.60%. In both runs, each policy case used fewer cycles in all 96 pairs. The successful alternative issuer case used the same four TLS 1.2 or five TLS 1.3 allocations as the successful name-constrained case. All native batches had zero reallocations and zero net heap growth.

Heap columns show **Rustls / native**. A separate instrumented build measures Rust global allocator calls on the client thread. This excludes internal C allocations. Counts, allocated bytes and positive reallocation growth are per operation. Net live and peak bytes cover each batch of 32 operations, or eight connections for cache fill after priming. Error text comparison runs outside the benchmark. The timed client checks the error kind without requesting a formatted message.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,782,965 | 2,834,321 | -73.63% |
| TLS 1.2 resumed | 3,368,584 | 1,551,289 | -54.16% |
| TLS 1.2 64 B | 134,667 | 125,362 | -7.92% |
| TLS 1.2 16 KiB | 221,969 | 175,336 | -20.70% |
| TLS 1.2 permitted names | 11,103,572 | 3,113,635 | -71.91% |
| TLS 1.2 alternate issuer | 11,565,126 | 3,633,713 | -69.26% |
| TLS 1.2 wrong purpose | 3,295,216 | 1,542,207 | -53.09% |
| TLS 1.2 outside permitted subtree | 3,745,630 | 1,966,418 | -47.52% |
| TLS 1.3 full | 5,004,408 | 2,659,736 | -47.24% |
| TLS 1.3 resumed | 2,893,888 | 2,005,242 | -31.58% |
| TLS 1.3 64 B | 134,090 | 125,173 | -6.86% |
| TLS 1.3 16 KiB | 219,555 | 180,710 | -17.54% |
| TLS 1.3 permitted names | 5,209,530 | 2,877,700 | -44.78% |
| TLS 1.3 alternate issuer | 5,173,506 | 2,849,028 | -46.81% |
| TLS 1.3 wrong purpose | 4,009,661 | 1,606,411 | -60.20% |
| TLS 1.3 outside permitted subtree | 4,480,160 | 2,040,088 | -54.78% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,819.19 / 7,744 | 13.47 / 0 | 3,198.12 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,900 / 7,744 | 8.62 / 0 | 2,792.75 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,900 / 7,744 | 8.53 / 0 | 2,796.25 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.2 permitted names | 92 / 4 | 27,669.5 / 7,744 | 13.59 / 0 | 3,214 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 alternate issuer | 96 / 4 | 28,585.25 / 7,744 | 15.66 / 0 | 3,306.94 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 wrong purpose | 67 / 6 | 24,639.94 / 6,641 | 17.38 / 0 | 3,266.5 / 0 | 0 / 0 | 12,443 / 6,641 |
| TLS 1.2 outside permitted subtree | 55 / 5 | 24,255.88 / 6,600 | 8.59 / 0 | 2,885.75 / 0 | 0 / 0 | 12,443 / 6,600 |
| TLS 1.3 full | 116 / 5 | 31,232.22 / 8,651 | 8.62 / 0 | 2,841.06 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 5 | 30,608 / 8,689 | 15.25 / 0 | 5,625.5 / 0 | 3,756 / 0 | 17,233 / 7,392 |
| TLS 1.3 resumed | 124 / 5 | 30,608 / 8,689 | 15.19 / 0 | 5,628 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| TLS 1.3 permitted names | 119 / 5 | 32,519.03 / 8,651 | 8.53 / 0 | 2,824.94 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 alternate issuer | 124 / 5 | 33,840.78 / 8,651 | 10.56 / 0 | 2,923.94 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 wrong purpose | 88 / 6 | 26,498.06 / 7,467 | 16.44 / 0 | 3,192.44 / 0 | 0 / 0 | 13,563 / 7,467 |
| TLS 1.3 outside permitted subtree | 76 / 5 | 26,114 / 7,426 | 7.53 / 0 | 2,781.31 / 0 | 0 / 0 | 13,563 / 7,426 |

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --policy --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::client:: tls::x509::
}
```

The Windows 7 x86 and x64 test binaries ran on the Windows development host. Windows 7 runtime behavior and timing remain unverified. These cases cover specific certificate policies. Other X.509 errors can still fall back to generic diagnostics. The [application](2026-12-13-tls-application.md) defaults to Rustls pending wider compatibility testing and independent cryptographic review.
