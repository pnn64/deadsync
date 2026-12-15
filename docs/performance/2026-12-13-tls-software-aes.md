# AES-GCM without mandatory x86-64 extensions

The [native TLS client](2026-12-13-tls-application.md) supports AES-128-GCM, AES-256-GCM and ChaCha20-Poly1305 on baseline x86-64. The default application still selects Rustls. This update adds no packages and keeps the existing 336-byte AES key storage. Neither CPU masks nor reference code appear in the application.

## Implementation

[Software AES](../../crates/deadlib-net/src/tls/record/software/mod.rs) processes eight counters together. Each byte position occupies eight bit planes, with one bit per counter. It reserves the first counter for the authentication tag. The other counters supply the payload keystream. A 2,064-byte read-only table encodes the public counter bits for all 129 groups a TLS record can need.

The [substitution circuit](../../crates/deadlib-net/src/tls/record/software/sbox.rs) uses the Boyar-Peralta forward S-box equations, following the [113-gate circuit catalogued by NIST](https://csrc.nist.gov/projects/circuit-complexity/list-of-circuits). Key expansion and record encryption use the same map. Round keys absorb its final affine constant. Tests independently compute each substitution from the field inverse and affine transformation in [FIPS 197](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.197-upd1.pdf).

[GHASH](../../crates/deadlib-net/src/tls/record/software/ghash.rs) uses integer multiplication on separated bit positions with SSE2. SSSE3 can select nibble products with register shuffles, keeping memory addresses independent of the selected nibble. A bit-by-bit test uses the field multiplication algorithm in [NIST SP 800-38D section 6.3](https://nvlpubs.nist.gov/nistpubs/legacy/sp/nistspecialpublication800-38d.pdf). The two mixed paths retain hardware AES or carryless multiplication when the other feature is missing.

## Reproduce

Use the [reference tool prerequisites](2026-12-13-tls-comparison.md) and run from the project root.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($cpu in 'sse2','no-clmul','pre-avx') {
    py tools/tls-reference/run.py --records --record-cpu $cpu --pairs 64
}
foreach ($cpu in 'no-aes','ssse3') {
    py tools/tls-reference/run.py --records --record-cpu $cpu --pairs 96
}
py tools/tls-reference/run.py --records --pairs 384
foreach ($cpu in 'sse2','ssse3','no-aes','no-clmul') {
    py tools/tls-reference/run.py --tls12 --record-cpu $cpu
    py tools/tls-reference/run.py --handshake --record-cpu $cpu
}
```

[The test harness](../../tools/tls-reference/record_cpu.rs) can only remove features from runtime dispatch. Each restricted record comparison also clears AVX and the extended feature words in AWS-LC through OPENSSL_ia32cap. SSE2 clears leaf 1 ECX. SSSE3 clears AES and PCLMULQDQ while retaining other pre-AVX features. The two mixed profiles clear just the indicated extension in addition to AVX and extended features. The separate handshake checks exercise the restricted native record layer against an unrestricted reference peer.

## Record costs

Windows x64, Xeon E5-2696 v4, Rustls 0.23.49 with AWS-LC, release optimization level 3, fat LTO, one codegen unit. Each operation encrypts a record and decrypts it in place with previously initialized traffic keys. The columns give median scheduled thread cycles per operation and the median change across alternating pairs. The host run used 384 pairs. The SSSE3 and no-AES runs used 96 pairs each. The remaining profiles used 64 pairs each. Each batch contains 4,096 operations at 64 bytes or 256 at 16 KiB. These timings isolate record processing. They exclude key expansion, handshake costs, socket I/O and network latency. CPU masking exercises the fallback implementations on this Xeon. Timings on actual older machines remain unknown.

| CPU profile | TLS | Cipher | Payload | Rustls cycles | Native cycles | Paired change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| SSE2 | 1.2 | AES-128 | 64 B | 13,677 | 4,599 | -66.49% |
| SSE2 | 1.2 | AES-128 | 16 KiB | 1,024,071 | 648,206 | -36.62% |
| SSE2 | 1.2 | AES-256 | 64 B | 18,417 | 5,845 | -68.59% |
| SSE2 | 1.2 | AES-256 | 16 KiB | 1,320,889 | 818,887 | -37.91% |
| SSE2 | 1.3 | AES-128 | 64 B | 20,002 | 5,023 | -74.88% |
| SSE2 | 1.3 | AES-128 | 16 KiB | 1,094,733 | 669,898 | -37.43% |
| SSE2 | 1.3 | AES-256 | 64 B | 25,518 | 5,925 | -77.10% |
| SSE2 | 1.3 | AES-256 | 16 KiB | 1,260,158 | 781,224 | -38.42% |
| SSSE3 | 1.2 | AES-128 | 64 B | 2,785 | 2,516 | -7.84% |
| SSSE3 | 1.2 | AES-128 | 16 KiB | 374,476 | 310,551 | -16.72% |
| SSSE3 | 1.2 | AES-256 | 64 B | 3,319 | 3,189 | -2.77% |
| SSSE3 | 1.2 | AES-256 | 16 KiB | 461,533 | 385,054 | -16.18% |
| SSSE3 | 1.3 | AES-128 | 64 B | 3,245 | 2,799 | -14.00% |
| SSSE3 | 1.3 | AES-128 | 16 KiB | 379,843 | 314,456 | -16.78% |
| SSSE3 | 1.3 | AES-256 | 64 B | 3,669 | 3,321 | -10.22% |
| SSSE3 | 1.3 | AES-256 | 16 KiB | 442,780 | 370,737 | -15.90% |
| No AES-NI | 1.2 | AES-128 | 64 B | 1,952 | 1,725 | -11.39% |
| No AES-NI | 1.2 | AES-128 | 16 KiB | 228,220 | 199,821 | -12.46% |
| No AES-NI | 1.2 | AES-256 | 64 B | 2,354 | 2,271 | -3.12% |
| No AES-NI | 1.2 | AES-256 | 16 KiB | 311,455 | 270,427 | -13.63% |
| No AES-NI | 1.3 | AES-128 | 64 B | 2,253 | 1,741 | -22.97% |
| No AES-NI | 1.3 | AES-128 | 16 KiB | 226,964 | 199,008 | -12.36% |
| No AES-NI | 1.3 | AES-256 | 64 B | 2,807 | 2,378 | -15.05% |
| No AES-NI | 1.3 | AES-256 | 16 KiB | 312,379 | 269,199 | -13.58% |
| No PCLMULQDQ | 1.2 | AES-128 | 64 B | 2,003 | 1,332 | -33.80% |
| No PCLMULQDQ | 1.2 | AES-128 | 16 KiB | 179,820 | 154,121 | -15.18% |
| No PCLMULQDQ | 1.2 | AES-256 | 64 B | 1,916 | 1,310 | -31.12% |
| No PCLMULQDQ | 1.2 | AES-256 | 16 KiB | 193,310 | 171,967 | -10.37% |
| No PCLMULQDQ | 1.3 | AES-128 | 64 B | 2,320 | 1,553 | -32.55% |
| No PCLMULQDQ | 1.3 | AES-128 | 16 KiB | 188,141 | 161,366 | -14.52% |
| No PCLMULQDQ | 1.3 | AES-256 | 64 B | 2,400 | 1,673 | -31.64% |
| No PCLMULQDQ | 1.3 | AES-256 | 16 KiB | 193,068 | 172,716 | -10.76% |
| Pre-AVX | 1.2 | AES-128 | 64 B | 1,132 | 439 | -61.57% |
| Pre-AVX | 1.2 | AES-128 | 16 KiB | 31,389 | 22,582 | -27.95% |
| Pre-AVX | 1.2 | AES-256 | 64 B | 1,216 | 543 | -55.71% |
| Pre-AVX | 1.2 | AES-256 | 16 KiB | 37,948 | 27,832 | -27.50% |
| Pre-AVX | 1.3 | AES-128 | 64 B | 1,285 | 466 | -64.05% |
| Pre-AVX | 1.3 | AES-128 | 16 KiB | 31,203 | 21,533 | -30.34% |
| Pre-AVX | 1.3 | AES-256 | 64 B | 1,391 | 565 | -59.96% |
| Pre-AVX | 1.3 | AES-256 | 16 KiB | 37,539 | 27,391 | -27.58% |
| Host | 1.2 | AES-128 | 64 B | 1,139 | 438 | -61.42% |
| Host | 1.2 | AES-128 | 16 KiB | 22,599 | 21,914 | -2.90% |
| Host | 1.2 | AES-256 | 64 B | 1,213 | 548 | -54.80% |
| Host | 1.2 | AES-256 | 16 KiB | 30,791 | 27,663 | -9.86% |
| Host | 1.3 | AES-128 | 64 B | 1,279 | 470 | -63.47% |
| Host | 1.3 | AES-128 | 16 KiB | 22,883 | 21,953 | -4.29% |
| Host | 1.3 | AES-256 | 64 B | 1,300 | 519 | -59.38% |
| Host | 1.3 | AES-256 | 16 KiB | 30,480 | 27,068 | -11.54% |

The initial 64-pair host comparison had a 1.99% median improvement on TLS 1.2 AES-128 at 16 KiB, with a 0.64% regression in the first half. The 384-pair repeat measured a 2.90% improvement, with gains of 2.89% and 2.90% in its two halves. SSSE3 and no-AES were also repeated because the initial minimum gains were 3.19% and 6.64%.

All 48 AES comparisons and 24 ChaCha20 controls showed lower median cycles in both halves of each run. Each profile has raw counters and a full summary in `target/tls-check/records-<profile>`. The host run uses `target/tls-check/records`.

The separate Rust allocator run used 1,000 operations for short payloads and 256 for large ones. Rustls allocated once per AES operation, requesting 86 or 93 bytes at 64 bytes and 16,406 or 16,413 bytes at 16 KiB. Native records reused the caller's buffer and allocated zero bytes. Both implementations recorded zero reallocations, zero positive reallocation growth and zero net live growth. These counters exclude allocations inside native AWS-LC.

## Compatibility checks

The comparison checks exact record bytes, mutual decryption, malformed inputs, corruption, exhausted sequence numbers and loopback exchanges. All 13 record tests passed under each of the four fallback profiles, including both TLS versions at every length through 16 KiB. The four profiles also passed full and resumed TLS 1.2 and 1.3 handshakes against Rustls, plus the OpenSSL legacy TLS 1.2 master secret check. The native network suite passed 137 unit tests and two integration tests. The full native application passed cargo check on Windows x64. The native library built for Windows 7 x64. Release object generation covered the record layer on Linux, FreeBSD and macOS x64.

This work addresses the x86-64 record instruction requirements. See the [32-bit x86 and ARM64 results](2026-12-13-tls-ports.md) for other targets. Physical Windows 7 execution, configuration and logging parity and independent cryptographic review remain open.
