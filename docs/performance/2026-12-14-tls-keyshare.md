# TLS 1.2 server key exchange

The [native client](../../crates/deadlib-net/src/tls/client/tls12.rs) parses the signed ECDHE parameters before reading CertificateRequest and ServerHelloDone. It checks the certificate chain and the signature over both randoms and the original parameter bytes before accepting the selected group. A malformed ServerHelloDone therefore takes precedence over a bad signature. A bad signature takes precedence over an unsupported group.

## Compatibility

The [local peer](../../tools/tls-reference/keyshare.rs) signs custom parameters, substitutes malformed messages and supplies successful X25519, P-256 and P-384 controls. The harness compares the client error kind and message, the server's observation, the handshake kind and the length of any public client share. Each successful connection echoes one byte.

All 300 comparisons matched Rustls 0.23.49 with AWS-LC. Each of the 30 cases ran with 16 KiB and seven-byte reads for RSA, ECDSA P-256, P-384, P-521 and Ed25519 leaf keys.

| Server input | Client result | Peer alert | Client public share |
| --- | --- | --- | --- |
| Missing or truncated ECDHE parameters | MissingKeyExchange | DecodeError | None |
| Extra data in ServerHelloDone | TrailingData | DecodeError | None |
| Authenticated but unoffered group | SelectedUnofferedKxGroup | IllegalParameter | None |
| Invalid X25519, P-256 or P-384 public key | InvalidKeyShare | IllegalParameter | 32, 65 or 97 bytes |

For invalid public keys Rustls has already queued ClientKeyExchange when agreement fails. The native client sends the same public message before the fatal alert. The harness only checks this ordering in the exchange fixtures. A peer requiring client authentication can stop reading earlier.

## Windows x64 loopback results

The [benchmark](../../tools/tls-reference/bench.rs) used a P-256 leaf, a separate server thread and alternating client order. Each run had 96 paired batches of four connections. Successful connections include a one-byte echo. Rejections include the alert. Cycles are client-thread medians per operation from the first run. Changes are median paired cycle ratios minus one. The repeat recorded cycles only.

| TLS 1.2 operation | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| X25519 | 4,618,225 | 2,197,606 | -52.66% | -52.03% |
| P-256 | 4,072,630 | 2,196,537 | -46.04% | -45.03% |
| P-384 | 10,219,316 | 2,777,580 | -73.17% | -74.51% |
| Invalid X25519 | 4,315,974 | 1,978,765 | -54.30% | -56.83% |
| Invalid P-256 | 3,668,613 | 1,896,946 | -48.45% | -50.54% |
| Invalid P-384 | 5,153,998 | 2,043,216 | -60.21% | -63.24% |
| Unoffered group | 3,729,085 | 1,909,732 | -49.11% | -50.49% |
| Extra ServerHelloDone byte | 3,381,755 | 1,601,362 | -52.47% | -54.34% |

The native client used fewer cycles in all 16 workloads in both runs, including full and resumed TLS 1.2 and 1.3 handshakes and established 64-byte and 16 KiB round trips. These measurements cover the entire client operation on this host.

The separate Rust allocator run measured 32 connections per workload. For each of the three successful exchanges, Rustls made 90 allocations and requested 26,318 to 26,821 bytes per operation. The native client made four allocations and requested 7,744 bytes. Each native rejection above used five allocations and 6,608 bytes. All eight native workloads had zero reallocation growth and zero net live bytes. These counters exclude allocations internal to AWS-LC.

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --keyshare --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
```
