# TLS 1.3 transcript, Finished and traffic secrets

The [client key schedule](../../crates/deadlib-net/src/tls/schedule/mod.rs) uses DeadSync's existing SHA-256, SHA-384, HMAC and HKDF implementations. It runs in tests only. Production keeps Rustls. This step adds no packages or third-party implementation code.

## Windows x64 results

Intel Xeon E5-2696 v4, Rust 1.100.0, opt-level 3, fat LTO, one codegen unit, panic abort. The [comparison](../../tools/tls-reference/schedule_bench.rs) uses the public Rustls 0.23.49 AWS-LC hash and HKDF providers to perform the reference operations. Rustls keeps its internal key schedule private. These numbers measure the cost of the listed operations on matching handshake inputs. They cannot predict the total cost of a new TLS client.

Cycle columns show median thread cycles per operation over 256 alternating batch pairs. The change is the median paired ratio minus one. Both halves of the run favored DeadSync for every workload. The heap columns give reference costs per operation. **DeadSync recorded zero Rust allocations and zero bytes allocated in all ten workloads.** Both sides had zero reallocations, positive allocation growth and net live heap change. The counters exclude stack storage and AWS-LC native memory.

| Digest | Workload | Reference cycles | DeadSync cycles | Change | Reference allocations | Reference bytes |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| SHA-256 | Full key schedule | 96,820 | 59,063 | −39.47% | 29 | 3,528 |
| SHA-256 | Resumed key schedule | 89,717 | 56,309 | −37.04% | 29 | 3,528 |
| SHA-256 | Transcript | 13,031 | 12,058 | −7.55% | 1 | 72 |
| SHA-256 | Resumption binder | 14,445 | 12,234 | −15.62% | 7 | 1,464 |
| SHA-256 | Key update | 8,603 | 6,216 | −27.91% | 4 | 144 |
| SHA-384 | Full key schedule | 113,557 | 67,970 | −39.64% | 29 | 3,768 |
| SHA-384 | Resumed key schedule | 111,880 | 72,288 | −35.60% | 29 | 3,768 |
| SHA-384 | Transcript | 12,039 | 10,254 | −15.06% | 1 | 72 |
| SHA-384 | Resumption binder | 17,167 | 15,038 | −11.88% | 7 | 1,528 |
| SHA-384 | Key update | 10,998 | 8,254 | −24.95% | 4 | 176 |

Full and resumed batches each replay 32 key schedules. They start with encoded hellos, an X25519 result and, on resumption, an accepted ticket secret. Each side hashes the handshake, verifies server Finished, generates client Finished, derives both directions' handshake and application keys and IVs, and computes the exporter master, resumption master and one ticket secret. The full path precomputes the public salt for an absent PSK. Tests recompute it for each hash. The benchmark excludes certificate validation, key exchange, message encoding, record encryption and network I/O.

Transcript batches take four hash snapshots per transcript over 192 operations. Binder batches use 128 truncated ClientHellos. Key update batches advance one direction 256 times, deriving a new key and IV each time. The allocator build uses the same batch sizes. The two measured suites use AES-128-GCM and AES-256-GCM respectively, with an RSA-2048 leaf certificate.

## Verification

- [Permanent tests](../../crates/deadlib-net/src/tls/schedule/tests.rs) reproduce the [RFC 8448 section 3 trace](https://www.rfc-editor.org/rfc/rfc8448#section-3) from encoded hellos through the first ticket secret. They also check fragmented input, altered transcripts, every single-byte position in a Finished tag, malformed lengths and the effect of optional client messages on the [RFC 8446 transcript](https://www.rfc-editor.org/rfc/rfc8446#section-4.4.1) and [key schedule](https://www.rfc-editor.org/rfc/rfc8446#section-7.1).
- The [in-memory replay](../../tools/tls-reference/schedule_peer.rs) passed on Windows x64 and Linux x64 under WSL. Each platform exercised 24 connections across AES-128-GCM, AES-256-GCM and ChaCha20-Poly1305, with temporary RSA and ECDSA certificates. Each combination exercised a full handshake, a full handshake with HelloRetryRequest, and resumption after each. The replay verifies both Finished messages and the exporter master secret, derives a ticket PSK, checks the next ClientHello binder, and decrypts both directions before and after a KeyUpdate.
- Eight isolated tests passed for the Windows 7 x64 MSVC target running on Windows 11. The isolated schedule cross-built for Windows x86 and ARM64, macOS x64 and ARM64, and FreeBSD x64. Actual Windows 7 execution and performance on other CPUs remain unverified.
- The Finished comparison reduces every equal-length input with XOR and OR. Standalone optimized Windows x64 assembly checks for 32 and 48 bytes showed a length branch and a vector reduction without an early exit on differing bytes. This observation on one compiler and target provides no general timing guarantee.

Rustls still generates and parses handshake messages, authenticates the peer and manages sessions. The replay takes the shared secret from an instrumented Rustls exchange inside the test process. Independent certificate verification, complete client integration and independent cryptographic review remain outstanding.

## Reproduce

Use the repository root with the reference packages cached and OpenSSL available for temporary test certificates.

```powershell
cargo test --locked --offline -p deadlib-net -p deadlib-hash -p deadlib-random
py tools/tls-reference/run.py --schedule --pairs 256
```

The runner writes raw counters and a summary under `target/tls-check/schedule/`.
