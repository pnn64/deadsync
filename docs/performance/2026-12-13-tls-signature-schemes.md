# Server signature schemes and lengths

Both [TLS 1.2](../../crates/deadlib-net/src/tls/client/tls12.rs) and [TLS 1.3](../../crates/deadlib-net/src/tls/client/handshake.rs) use a two-byte scheme followed by a two-byte length and the signature. The [parser](../../crates/deadlib-net/src/tls/client/parse.rs) borrows the exact signature from the handshake. A correct zero length reaches the verifier. Missing bytes or trailing data produce a decoding error before signature verification.

## Behavior

The [local peer](../../tools/tls-reference/proofs.rs) can change the scheme announced by the signer or [replace the signature field](../../tools/tls-reference/flight.rs) while preserving the TLS 1.2 key exchange parameters or TLS 1.3 record authentication. Each case checks the full client error text and kind, plus the alert decoded by the server.

| Input | Rustls and native client result | Alert |
| --- | --- | --- |
| TLS 1.2 scheme outside the cipher suite's signature family | SignedKxWithWrongAlgorithm | IllegalParameter |
| TLS 1.2 SHA-1 scheme in the right family | SignedHandshakeWithUnadvertisedSigScheme | IllegalParameter |
| TLS 1.3 unknown scheme, SHA-1 or RSA PKCS#1 v1.5 | SignedHandshakeWithUnadvertisedSigScheme | IllegalParameter |
| Supported scheme incompatible with the public key after suite checks | UnsupportedSignatureAlgorithmForPublicKeyContext with both DER algorithm identifiers | DecryptError |
| Supported scheme and compatible key with an empty signature | BadSignature | DecryptError |
| TLS 1.2 malformed signature vector | MissingKeyExchange | DecodeError |
| TLS 1.3 missing scheme or length | MissingData for SignatureScheme or u16 | DecodeError |
| TLS 1.3 body shorter or longer than the declared signature | MessageTooShort or TrailingData | DecodeError |

Before the fix, 41 of the first 44 RSA comparisons differed in the diagnostic or alert. The final matrix includes eight signer overrides, eight malformed fields and ten length-correct empty signatures. All 520 comparisons matched across TLS 1.2 and 1.3, read limits of 16 KiB and seven bytes, and RSA, ECDSA P-256, P-384, P-521 and Ed25519 keys. The command below generates all five local certificates. Separate streamed TLS 1.3 checks passed with ML-DSA-44, ML-DSA-65 and ML-DSA-87.

## Performance

The four rejection workloads use scheme 0xfefe, ECDSA with SHA-1, Ed25519 with an ECDSA public key, and a two-byte signature field containing only one byte. The TLS 1.3 truncated case uses the test peer's ChaCha20-Poly1305 suite. For each workload the two clients connect to the same server configuration.

The [benchmark](../../tools/tls-reference/bench.rs) runs a loopback ECDSA P-256 server on a separate thread. Each rejection measures a connection through the error response. The client checks the error kind without formatting text and the server verifies the received alert. Full and resumed controls include a one-byte echo. The 64-byte and 16 KiB controls reuse an established connection.

The Windows x64 host used an Intel Xeon E5-2696 v4. Rustls 0.23.49 with AWS-LC and the native client ran in the same release executable with optimization level 3, fat LTO and one codegen unit. Cycles are median client-thread cycles per operation. The change is the median paired ratio minus one across 96 pairs with alternating execution order. Each timed batch covers four connections or 32 established round trips.

Heap columns show **Rustls / native**. A separate instrumented build measures Rust global allocator calls on the client thread. This excludes internal C allocations. Counts, allocated bytes and positive reallocation growth are per operation. Net live and peak bytes cover each batch of 32 operations, or eight connections for cache fill after priming.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,312,659 | 2,741,281 | -73.29% |
| TLS 1.2 resumed | 3,370,039 | 1,539,683 | -54.52% |
| TLS 1.2 64 B | 137,150 | 128,555 | -5.98% |
| TLS 1.2 16 KiB | 218,979 | 174,232 | -20.96% |
| TLS 1.2 unknown scheme | 3,452,955 | 1,662,822 | -51.58% |
| TLS 1.2 legacy scheme | 3,483,246 | 1,693,991 | -51.17% |
| TLS 1.2 wrong key | 3,514,195 | 1,717,149 | -51.24% |
| TLS 1.2 truncated signature | 3,440,086 | 1,804,537 | -47.14% |
| TLS 1.3 full | 5,023,395 | 2,627,168 | -47.70% |
| TLS 1.3 resumed | 2,896,576 | 1,993,005 | -31.14% |
| TLS 1.3 64 B | 132,468 | 124,992 | -5.99% |
| TLS 1.3 16 KiB | 221,181 | 182,106 | -17.69% |
| TLS 1.3 unknown scheme | 4,523,291 | 2,117,022 | -52.95% |
| TLS 1.3 legacy scheme | 4,513,578 | 2,123,333 | -53.16% |
| TLS 1.3 wrong key | 4,624,398 | 2,180,952 | -52.95% |
| TLS 1.3 truncated signature | 4,438,812 | 2,198,814 | -50.40% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,821.12 / 7,744 | 13.56 / 0 | 3,191.31 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,902 / 7,744 | 8.5 / 0 | 2,783 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,902 / 7,744 | 8.66 / 0 | 2,810.56 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.2 unknown scheme | 53 / 5 | 23,777.94 / 6,608 | 8.41 / 0 | 2,858.75 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.2 legacy scheme | 54 / 5 | 23,810.31 / 6,608 | 10.62 / 0 | 3,020.38 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.2 wrong key | 60 / 6 | 23,882.06 / 6,627 | 10.5 / 0 | 3,018.25 / 0 | 0 / 0 | 12,443 / 6,627 |
| TLS 1.2 truncated signature | 48 / 5 | 22,173 / 6,608 | 7.5 / 0 | 2,773.94 / 0 | 0 / 0 | 12,443 / 6,608 |
| TLS 1.3 full | 116 / 5 | 31,234.91 / 8,651 | 8.56 / 0 | 2,838.38 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 5 | 30,611 / 8,689 | 15.25 / 0 | 5,604.5 / 0 | 3,762 / 0 | 17,239 / 7,392 |
| TLS 1.3 resumed | 124 / 5 | 30,611 / 8,689 | 15.31 / 0 | 5,641.38 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| TLS 1.3 unknown scheme | 74 / 5 | 25,635.97 / 7,434 | 7.44 / 0 | 2,764.06 / 0 | 0 / 0 | 13,563 / 7,434 |
| TLS 1.3 legacy scheme | 74 / 5 | 25,636.12 / 7,434 | 7.56 / 0 | 2,781.44 / 0 | 0 / 0 | 13,563 / 7,434 |
| TLS 1.3 wrong key | 80 / 6 | 25,708.06 / 7,453 | 7.47 / 0 | 2,772.94 / 0 | 0 / 0 | 13,563 / 7,453 |
| TLS 1.3 truncated signature | 73 / 5 | 25,437 / 7,434 | 7.47 / 0 | 2,785.38 / 0 | 0 / 0 | 13,563 / 7,434 |

Across the eight rejection workloads, the native client used 47.14% to 53.16% fewer cycles in the table above. A second run of 96 pairs with a freshly issued P-256 certificate measured 47.58% to 55.47% fewer cycles. In both runs the native client used fewer cycles in every rejection pair and had a lower median on all eight successful workloads.

One additional run of the combined checks exited after reporting successful TLS 1.2 checks on the final fixture. The exit occurred after all 520 signature checks passed. The full five-fixture rerun with individual logs passed. The cause of the earlier exit remains unknown.

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --schemes --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::client:: tls::x509::
}
```

The Windows 7 x86 and x64 test binaries ran on the Windows development host. Windows 7 runtime behavior and timing remain unverified. The [application](2026-12-13-tls-application.md) defaults to Rustls pending wider compatibility testing and independent cryptographic review.
