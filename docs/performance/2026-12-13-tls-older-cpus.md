# TLS record costs on older x86-64 instruction sets

[DeadSync's native TLS build](2026-12-13-tls-application.md) can now use ChaCha20-Poly1305 on baseline x86-64. At this stage AES-GCM required AES-NI, PCLMULQDQ and SSSE3. The subsequent [software AES implementation](2026-12-13-tls-software-aes.md) removes that requirement. The default build uses Rustls.

The [two-operand AES loop](../../crates/deadlib-net/src/tls/record/legacy.s) handles six counters alongside six GHASH products without AVX. The [four-block ChaCha20 loop](../../crates/deadlib-net/src/tls/record/chacha/four.rs) interleaves sixteen Poly1305 blocks with the first eight double rounds. It uses byte shuffles when SSSE3 is available and shifts and word shuffles otherwise. Short records process two or three ChaCha20 blocks together, including the authenticator key. AVX2 and BMI2 still select the eight-block implementation.

## Reproduce

Run from the root with the [comparison prerequisites](2026-12-13-tls-comparison.md).

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --records --record-cpu pre-avx --pairs 128
py tools/tls-reference/run.py --records --record-cpu sse2 --pairs 128
py tools/tls-reference/run.py --records --pairs 128
```

The [runner](../../tools/tls-reference/run.py) writes raw counters under `target/tls-check/records-pre-avx`, `records-sse2` and `records`. The masks apply to the standalone comparison. The production library always checks features at runtime.

- Pre-AVX disables AVX, AVX2 and BMI2 in the record comparison. AWS-LC gets `OPENSSL_ia32cap=~0x1000000000000000:0`. Both sides retain AES, PCLMULQDQ and SSSE3.
- The original SSE2 run covered ChaCha20 only. The updated command also tests AES. The comparison disables SSSE3 as well as AVX, AVX2, BMI2, AES and PCLMULQDQ. AWS-LC gets `OPENSSL_ia32cap=~0xffffffff00000000:0`, clearing the leaf 1 ECX and extended feature words.
- Host uses automatic detection for both implementations.

## Windows x64 measurements

Xeon E5-2696 v4, Rustls 0.23.49 with AWS-LC, release optimization level 3, fat LTO and one codegen unit. Each operation seals and opens a TLS record using initialized keys. The columns give median scheduled thread cycles per operation and the median paired percentage change. Each workload used 128 alternating pairs of 4,096 operations at 64 bytes or 256 operations at 16 KiB. CPU feature masks exercise fallback dispatch on the same host. Actual performance on legacy processors and Windows 7 remains unmeasured.

| CPU profile | TLS | Cipher | Payload | Rustls cycles | Native cycles | Paired change |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| Pre-AVX | 1.2 | AES-128-GCM | 64 B | 1,118 | 400 | -64.26% |
| Pre-AVX | 1.2 | AES-128-GCM | 16 KiB | 31,178 | 21,935 | -29.64% |
| Pre-AVX | 1.2 | AES-256-GCM | 64 B | 1,229 | 514 | -58.22% |
| Pre-AVX | 1.2 | AES-256-GCM | 16 KiB | 38,111 | 27,563 | -27.70% |
| Pre-AVX | 1.2 | ChaCha20-Poly1305 | 64 B | 1,569 | 1,020 | -34.92% |
| Pre-AVX | 1.2 | ChaCha20-Poly1305 | 16 KiB | 84,483 | 71,838 | -14.98% |
| Pre-AVX | 1.3 | AES-128-GCM | 64 B | 1,279 | 427 | -66.65% |
| Pre-AVX | 1.3 | AES-128-GCM | 16 KiB | 31,517 | 22,074 | -29.97% |
| Pre-AVX | 1.3 | AES-256-GCM | 64 B | 1,420 | 543 | -61.68% |
| Pre-AVX | 1.3 | AES-256-GCM | 16 KiB | 38,605 | 27,623 | -28.25% |
| Pre-AVX | 1.3 | ChaCha20-Poly1305 | 64 B | 1,604 | 1,288 | -19.94% |
| Pre-AVX | 1.3 | ChaCha20-Poly1305 | 16 KiB | 85,588 | 72,376 | -14.89% |
| SSE2 | 1.2 | ChaCha20-Poly1305 | 64 B | 2,998 | 1,048 | -64.97% |
| SSE2 | 1.2 | ChaCha20-Poly1305 | 16 KiB | 251,009 | 84,598 | -66.45% |
| SSE2 | 1.3 | ChaCha20-Poly1305 | 64 B | 3,753 | 1,322 | -64.78% |
| SSE2 | 1.3 | ChaCha20-Poly1305 | 16 KiB | 254,728 | 85,461 | -66.53% |
| Host | 1.2 | AES-128-GCM | 64 B | 1,134 | 409 | -63.80% |
| Host | 1.2 | AES-128-GCM | 16 KiB | 23,849 | 21,643 | -9.83% |
| Host | 1.2 | AES-256-GCM | 64 B | 1,148 | 474 | -58.63% |
| Host | 1.2 | AES-256-GCM | 16 KiB | 31,483 | 26,098 | -17.13% |
| Host | 1.2 | ChaCha20-Poly1305 | 64 B | 1,391 | 976 | -29.78% |
| Host | 1.2 | ChaCha20-Poly1305 | 16 KiB | 49,838 | 43,883 | -11.42% |
| Host | 1.3 | AES-128-GCM | 64 B | 1,328 | 437 | -66.58% |
| Host | 1.3 | AES-128-GCM | 16 KiB | 24,372 | 21,892 | -10.62% |
| Host | 1.3 | AES-256-GCM | 64 B | 1,409 | 542 | -61.52% |
| Host | 1.3 | AES-256-GCM | 16 KiB | 31,795 | 27,037 | -14.42% |
| Host | 1.3 | ChaCha20-Poly1305 | 64 B | 1,454 | 1,072 | -26.46% |
| Host | 1.3 | ChaCha20-Poly1305 | 16 KiB | 50,537 | 44,587 | -11.54% |

All 28 comparisons had lower median paired cycles for the native implementation in both halves. The separate Rust allocator run used 1,000 operations at 64 bytes and 256 at 16 KiB. Rustls allocated once per operation, with 85 to 93 bytes for short records or 16,405 to 16,413 bytes for large records. Native code reused a caller-provided record buffer and allocated zero bytes. Neither implementation reallocated memory. Positive reallocation growth and net live growth were both zero. These measurements exclude native AWS-LC allocations, key setup, handshakes and socket I/O.

## Verification

The standalone comparison checked exact wire bytes, mutual decryption, malformed records, sequence limits, corrupted authentication tags, fragmented loopback traffic and close alerts. Native tests also exercised every payload length through 16 KiB and compared fallback paths across block boundaries. On Windows the native network suite passed 134 unit tests and two integration tests. The native library built for Windows 7 x64, and the record code compiled to x86-64 object files for Linux, FreeBSD and macOS. Independent cryptographic review remains outstanding.
