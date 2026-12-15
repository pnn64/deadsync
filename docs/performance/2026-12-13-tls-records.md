# TLS 1.2 and 1.3 AES-GCM and ChaCha20-Poly1305 record measurements

[DeadSync's experimental record layer](../../crates/deadlib-net/src/tls/record/mod.rs) uses Rust, x86-64 intrinsics and inline assembly. It compiles independently with the standard library. The [application](2026-12-13-tls-application.md) uses this code with the native-tls feature and defaults to Rustls. See the [pre-AVX results](2026-12-13-tls-older-cpus.md) and [software AES comparison](2026-12-13-tls-software-aes.md) for the updated CPU requirements.

## Reproduce

Run from the repository root with the prerequisites in the [TLS comparison report](2026-12-13-tls-comparison.md). The original AES-GCM path required x86-64 with AES, PCLMULQDQ, SSSE3 and AVX. The [ChaCha20-Poly1305 path](../../crates/deadlib-net/src/tls/record/chacha.rs) originally required x86-64 with AVX2 and BMI2. The regular comparison exercises all three ciphers.

```powershell
cargo test --locked --offline -p deadlib-net
py tools/tls-reference/run.py --records --pairs 384
```

The runner writes raw counters and a summary to `target/tls-check/records/`. The full client comparison has separate outputs. Combining `--records` with `--require-candidate` fails because this component cannot perform a handshake.

## Windows x64 results

Intel Xeon E5-2696 v4, Rust 1.100.0, opt-level 3, fat LTO, one codegen unit, panic abort. The reference uses Rustls 0.23.49 with AWS-LC. Each operation encrypts a payload into a complete wire record and decrypts that record in place. Both sides start with initialized keys. This isolates the record operation from key setup, handshake, socket I/O and stream buffering.

The cycle run alternated the order over 384 pairs of batches, with 4,096 operations per small batch and 256 per large batch. Cycle columns show median thread cycles per operation. The change is the median of the paired ratios. The separate heap run used 1,000 operations per small workload and 256 per large workload.

| Protocol | Cipher | Payload | Rustls cycles | DeadSync cycles | Paired change | Rustls allocations | DeadSync allocations |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 | AES-128-GCM | 64 B | 1,149 | 372 | -67.29% | 1 × 93 B | 0 |
| TLS 1.2 | AES-128-GCM | 16 KiB | 21,295 | 20,438 | -3.82% | 1 × 16,413 B | 0 |
| TLS 1.2 | AES-256-GCM | 64 B | 1,219 | 476 | -60.98% | 1 × 93 B | 0 |
| TLS 1.2 | AES-256-GCM | 16 KiB | 30,070 | 26,919 | -10.39% | 1 × 16,413 B | 0 |
| TLS 1.2 | ChaCha20-Poly1305 | 64 B | 1,443 | 1,003 | -30.15% | 1 × 85 B | 0 |
| TLS 1.2 | ChaCha20-Poly1305 | 16 KiB | 48,768 | 45,102 | -7.34% | 1 × 16,405 B | 0 |
| TLS 1.3 | AES-128-GCM | 64 B | 1,141 | 353 | -69.05% | 1 × 86 B | 0 |
| TLS 1.3 | AES-128-GCM | 16 KiB | 19,925 | 19,090 | -4.96% | 1 × 16,406 B | 0 |
| TLS 1.3 | AES-256-GCM | 64 B | 1,198 | 425 | -64.55% | 1 × 86 B | 0 |
| TLS 1.3 | AES-256-GCM | 16 KiB | 28,015 | 24,999 | -11.07% | 1 × 16,406 B | 0 |
| TLS 1.3 | ChaCha20-Poly1305 | 64 B | 1,269 | 907 | -28.08% | 1 × 86 B | 0 |
| TLS 1.3 | ChaCha20-Poly1305 | 16 KiB | 40,747 | 37,778 | -7.34% | 1 × 16,406 B | 0 |

Both 192-pair halves had lower median cycle counts for DeadSync in every workload. The smallest paired improvement was 3.82% for TLS 1.2 AES-128 at 16 KiB, where DeadSync used fewer cycles in 287 of 384 pairs. Individual timings varied.

Both implementations had zero reallocations, zero positive reallocation growth and zero net live heap growth across all twelve workloads. Native AWS-LC allocations are outside the Rust allocator counters. DeadSync reuses a caller-provided 16,432-byte aligned buffer reserved before measurement and uses stack space for cipher state. AES-GCM shares an 8 KiB table of public counter masks across connections. The full client's 28,672 B of growth on large exchanges includes stream buffering and remains unaddressed by this test.

The initial ChaCha implementation ran encryption and authentication separately. On 16 KiB records it took about 50% more cycles than Rustls in a 12-pair trial. The revised implementation interleaves eight ChaCha20 blocks with scalar Poly1305, then handles the tail in parallel pairs. Both protocol versions use a 12-byte IV with the sequence number mixed in. TLS 1.2 ChaCha20-Poly1305 omits the explicit nonce used by AES-GCM, saving eight bytes on the wire. See [RFC 7905 section 2](https://www.rfc-editor.org/rfc/rfc7905#section-2).

An earlier eight-block AES loop took 8.86% more cycles for TLS 1.2 and 12.50% more for TLS 1.3 on 16 KiB AES-128 records. The revised loop processes six blocks at a time, generates counters in pairs and handles the final four complete blocks together. The TLS 1.3 path combines authentication of the final content type and length. A 256-pair run after adding ChaCha measured a 0.93% slowdown for TLS 1.2 AES-128 at 16 KiB. Grouping output stores still left a 1.24% regression over 384 pairs. The final implementation uses four independent carryless multiplications per GHASH product instead of three with extra shuffles. It also removes six precomputed 16-byte values from each AES key. Small differences on large records can change with scheduling and CPU model.

## Verification and limits

- Standalone tests cover [NIST's AES-128-GCM example 2](https://csrc.nist.gov/CSRC/media/Projects/Cryptographic-Standards-and-Guidelines/documents/examples/AES_GCM.pdf), an AES-256-GCM known answer, [RFC 8439's ChaCha20-Poly1305 example](https://www.rfc-editor.org/rfc/rfc8439#section-2.8.2), all three ciphers with both protocols at every payload length from 0 through 16,384, sequence limits, invalid key lengths, authenticated TLS 1.3 padding, modified headers and oversized input. All eight tests passed on Windows x64 and Linux x64 under WSL. The Windows 7 x64 test executable ran on Windows 11. Actual Windows 7 execution remains unverified.
- Windows and WSL passed byte comparisons and cross-decryption against Rustls for 531 lengths, four trials, three ciphers and two protocol versions, giving 12,744 comparisons per certificate fixture. AES-256 and ChaCha tests use deterministic keys. An in-memory Rustls handshake produces matching AES-128 keys before measurement. Additional cases exercise truncation, replay and corruption of each byte following the header of a sample record. Each trial also checks a full record at the last allowed sequence number and corruption around block boundaries.
- Both platforms passed local RSA and ECDSA server tests for all six combinations. Rustls authenticated each ephemeral peer, negotiated keys, and handed the current sequence numbers and keys to the record implementation. The client then sent 32,769 bytes, validated fragmented replies and exchanged close alerts. TLS 1.3 tickets were disabled in this fixture.
- The standalone record comparison covers AES-GCM and ChaCha20-Poly1305. The [transport comparison](2026-12-13-tls-transport.md) covers the client and the rest of the handshake. It has received no independent cryptographic review. End-to-end speed and full behavioral parity remain unverified.
