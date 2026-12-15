# Server handshake signatures and certificate errors

The server signs its key exchange in TLS 1.2 and sends CertificateVerify in TLS 1.3. The [TLS 1.2 client](../../crates/deadlib-net/src/tls/client/tls12.rs) now reports an invalid signature through the plaintext alert path. The [TLS 1.3 client](../../crates/deadlib-net/src/tls/client/handshake.rs) sends the corresponding alert using its handshake write key.

The [X.509 verifier](../../crates/deadlib-net/src/tls/x509/mod.rs) distinguishes invalid ECDSA signature bytes from invalid certificate encoding. It checks both integers directly in the borrowed signature and rejects trailing data. The [alert mapping](../../crates/deadlib-net/src/tls/client/alert.rs) also distinguishes a reversed validity interval from ordinary expiry.

## Behavior

The [test peer](../../tools/tls-reference/proofs.rs) uses a local Rustls signer and can change the last signature byte, truncate the signature to one byte or return an empty signature. The TLS length field reflects the actual payload. Tests cover a directly issued leaf and a leaf with one intermediate. A valid proof must complete the handshake and echo one byte.

The [fixture generator](../../tools/tls-reference/run.py) also issues certificates with an end date before their start date and creates six controlled variations of each temporary leaf and intermediate. For certificate tests the server uses its normal signer. Each case runs over both TLS versions with reads capped at 16 KiB and at seven bytes. The harness compares the client's error kind and full text, plus the alert decoded by the server.

| Test input | Client diagnostic | Peer alert |
| --- | --- | --- |
| Changed, one-byte or empty handshake signature | BadSignature | DecryptError |
| Damaged certificate signature | BadSignature | DecryptError |
| End date before start date | Expired | CertificateExpired |
| Different inner and outer signature algorithms | SignatureAlgorithmMismatch | CertificateUnknown |
| Unsupported certificate version | UnsupportedCertVersion | CertificateUnknown |
| Duplicate basic constraints | ExtensionValueInvalid | CertificateUnknown |
| Malformed time or nonzero unused-bit count | BadEncoding | BadCertificate |

The initial RSA run found 28 mismatches across 40 cases. The native and Rustls clients agreed on acceptance and rejection but differed in diagnostics or alerts. After adding duplicate-extension cases and short reads, all 88 checks per fixture passed with RSA, ECDSA P-256, ECDSA P-384, ECDSA P-521 and Ed25519 leaf keys. The command below exercises RSA and P-256. The remaining fixtures used the same release executable and additional local certificates. The separate streamed TLS 1.3 handshake suite also passed with ML-DSA-44, ML-DSA-65 and ML-DSA-87. Those runs are outside the 440 proof comparisons.

## Performance

The [benchmark](../../tools/tls-reference/bench.rs) runs a loopback ECDSA P-256 server on a separate thread. Each rejection measures a connection through the error response. The client checks the error kind without formatting text and the server verifies the received alert. Full and resumed controls include a one-byte echo. The 64-byte and 16 KiB controls reuse an established connection.

The Windows x64 host used an Intel Xeon E5-2696 v4. Rustls 0.23.49 with AWS-LC and the native client ran in the same release executable with optimization level 3, fat LTO and one codegen unit. Cycles are median client-thread cycles per operation. The change is the median paired ratio minus one across 96 pairs with alternating execution order. Each timed batch covers four connections or 32 established round trips.

The eight rejection workloads used 49.35% to 55.30% fewer cycles in the table below. A second 96-pair run with fresh certificates measured reductions of 50.48% to 55.83%. Each rejection used fewer native cycles in all 96 pairs of both runs. The native client used five allocations per rejection. All native batches had zero reallocations and zero net heap growth.

Heap columns show **Rustls / native**. A separate instrumented build measures Rust global allocator calls on the client thread. This excludes internal C allocations. Counts, allocated bytes and positive reallocation growth are per operation. Net live and peak bytes cover each batch of 32 operations, or eight connections for cache fill after priming.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,986,771 | 2,882,063 | -73.91% |
| TLS 1.2 resumed | 3,476,770 | 1,580,812 | -54.65% |
| TLS 1.2 64 B | 140,051 | 130,332 | -6.73% |
| TLS 1.2 16 KiB | 222,768 | 176,204 | -21.27% |
| TLS 1.2 changed proof | 3,676,049 | 1,860,866 | -49.35% |
| TLS 1.2 one-byte proof | 3,532,002 | 1,683,620 | -52.37% |
| TLS 1.2 damaged certificate signature | 3,292,802 | 1,521,025 | -53.95% |
| TLS 1.2 reversed dates | 3,432,980 | 1,589,838 | -53.28% |
| TLS 1.3 full | 4,932,659 | 2,537,832 | -48.68% |
| TLS 1.3 resumed | 2,933,096 | 2,007,190 | -31.57% |
| TLS 1.3 64 B | 136,484 | 127,855 | -6.08% |
| TLS 1.3 16 KiB | 227,769 | 185,598 | -19.08% |
| TLS 1.3 changed proof | 4,790,094 | 2,292,787 | -52.42% |
| TLS 1.3 one-byte proof | 4,638,912 | 2,170,087 | -53.16% |
| TLS 1.3 damaged certificate signature | 4,427,370 | 1,969,601 | -55.30% |
| TLS 1.3 reversed dates | 4,489,434 | 2,016,327 | -54.98% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,820.88 / 7,744 | 13.41 / 0 | 3,187.31 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,902 / 7,744 | 8.5 / 0 | 2,761 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,902 / 7,744 | 8.59 / 0 | 2,804.38 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.2 changed proof | 54 / 5 | 23,810.31 / 6,600 | 10.5 / 0 | 2,999.5 / 0 | 0 / 0 | 12,443 / 6,600 |
| TLS 1.2 one-byte proof | 54 / 5 | 23,670 / 6,600 | 10.69 / 0 | 3,023.12 / 0 | 0 / 0 | 12,443 / 6,600 |
| TLS 1.2 damaged certificate signature | 53 / 5 | 23,777.81 / 6,600 | 8.5 / 0 | 2,870.81 / 0 | 0 / 0 | 12,443 / 6,600 |
| TLS 1.2 reversed dates | 53 / 5 | 23,777.75 / 6,600 | 8.44 / 0 | 2,868.75 / 0 | 0 / 0 | 12,443 / 6,600 |
| TLS 1.3 full | 116 / 5 | 31,234.88 / 8,651 | 8.53 / 0 | 2,821.56 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 5 | 30,611 / 8,689 | 14.75 / 0 | 5,540 / 0 | 3,762 / 0 | 17,239 / 7,392 |
| TLS 1.3 resumed | 124 / 5 | 30,611 / 8,689 | 15.19 / 0 | 5,624.88 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| TLS 1.3 changed proof | 74 / 5 | 25,635.81 / 7,426 | 7.47 / 0 | 2,756.38 / 0 | 0 / 0 | 13,563 / 7,426 |
| TLS 1.3 one-byte proof | 74 / 5 | 25,566 / 7,426 | 7.56 / 0 | 2,777.19 / 0 | 0 / 0 | 13,563 / 7,426 |
| TLS 1.3 damaged certificate signature | 74 / 5 | 25,636 / 7,426 | 7.34 / 0 | 2,762.06 / 0 | 0 / 0 | 13,563 / 7,426 |
| TLS 1.3 reversed dates | 74 / 5 | 25,636.19 / 7,426 | 7.69 / 0 | 2,804 / 0 | 0 / 0 | 13,563 / 7,426 |

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --proofs --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::client:: tls::x509::
}
```

The Windows 7 x86 and x64 test binaries ran on the Windows development host. Windows 7 runtime behavior and timing remain unverified. These cases cover specific signature and certificate failures. The [signature scheme comparisons](2026-12-13-tls-signature-schemes.md) cover unsupported schemes and malformed signature lengths. The [application](2026-12-13-tls-application.md) defaults to Rustls pending wider compatibility testing and independent cryptographic review.
