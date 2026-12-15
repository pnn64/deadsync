# TLS 1.3 client connections

See the [independent transport results](2026-12-13-tls-transport.md) for the later HTTP and WebSocket integration and the native-only build.

These results predate the [TLS 1.2 client and updated P-384 implementation](2026-12-13-tls12.md). The later report includes a new TLS 1.3 comparison.

The [blocking client](../../crates/deadlib-net/src/tls/client/mod.rs) is compiled for x86-64 tests. Its implementation depends on the standard library, deadlib-hash and deadlib-random. Production HTTP, WebSocket and Twitch connections still use Rustls. The comparison binary links Rustls for the reference client and server.

## What was measured

The [loopback comparison](../../tools/tls-reference/handshake.rs) runs Rustls 0.23.49 with AWS-LC on the server thread. Each side dials TCP, creates a client, authenticates the server or resumes a session, exchanges a five-byte echo and drops the stream. The server confirms the handshake kind for every connection. It issues one ticket. Each side primes its own cache once. Full connections disable resumption. Configuration, certificate issuance and priming are outside the measurements.

The timed chain has an RSA-2048 leaf and a constrained intermediate under a temporary root. Both clients use the same host, trust anchor and HTTP/1.1 ALPN. Each test selects a single TLS 1.3 suite with the default provider groups. The checks also run with an ECDSA leaf. Results cover this loopback workload on one Xeon E5-2696 v4. Builds use opt-level 3, fat LTO, one codegen unit and panic abort.

## Client cycles per connection

Each row gives the median of 192 paired batches of four connections. Execution order alternates. Change is the median paired ratio minus one. Windows measures scheduled thread cycles. Linux under WSL measures user-space hardware cycles with perf_event_open, so compare clients within each OS. All twelve workloads used fewer cycles in each half of the run. The Linux run used CPUs 8 through 31 and a temporary in-memory build directory.

| Platform | Suite and handshake | Rustls | DeadSync | Change |
| --- | --- | ---: | ---: | ---: |
| Windows | AES-128-GCM full | 4,476,099 | 2,218,349 | -50.36% |
| Windows | AES-128-GCM resumed | 2,626,126 | 1,581,936 | -39.66% |
| Windows | AES-256-GCM full | 4,711,293 | 2,437,959 | -48.26% |
| Windows | AES-256-GCM resumed | 2,768,855 | 1,738,769 | -37.31% |
| Windows | ChaCha20-Poly1305 full | 4,908,953 | 2,502,629 | -49.56% |
| Windows | ChaCha20-Poly1305 resumed | 2,828,422 | 1,992,127 | -30.31% |
| Linux | AES-128-GCM full | 1,508,618 | 1,439,565 | -4.50% |
| Linux | AES-128-GCM resumed | 653,798 | 592,228 | -9.37% |
| Linux | AES-256-GCM full | 1,534,041 | 1,452,318 | -5.25% |
| Linux | AES-256-GCM resumed | 692,883 | 610,239 | -11.97% |
| Linux | ChaCha20-Poly1305 full | 1,509,265 | 1,443,733 | -3.91% |
| Linux | ChaCha20-Poly1305 resumed | 655,216 | 593,875 | -9.40% |

## Elapsed microseconds per connection

Elapsed time also includes the server, socket waits and scheduling. The Linux full handshakes were close to a tie. The smallest median paired difference was 0.29%.

| Platform | Suite and handshake | Rustls | DeadSync | Change |
| --- | --- | ---: | ---: | ---: |
| Windows | AES-128-GCM full | 3,334.3 | 2,349.0 | -29.51% |
| Windows | AES-128-GCM resumed | 1,835.4 | 1,317.3 | -27.90% |
| Windows | AES-256-GCM full | 3,465.6 | 2,486.6 | -28.74% |
| Windows | AES-256-GCM resumed | 1,936.3 | 1,427.3 | -25.65% |
| Windows | ChaCha20-Poly1305 full | 3,588.3 | 2,516.2 | -29.59% |
| Windows | ChaCha20-Poly1305 resumed | 1,931.6 | 1,545.6 | -20.20% |
| Linux | AES-128-GCM full | 2,035.8 | 2,015.0 | -0.29% |
| Linux | AES-128-GCM resumed | 909.6 | 872.6 | -3.54% |
| Linux | AES-256-GCM full | 2,133.5 | 2,112.8 | -1.13% |
| Linux | AES-256-GCM resumed | 960.2 | 905.7 | -5.82% |
| Linux | ChaCha20-Poly1305 full | 2,107.8 | 2,093.4 | -0.68% |
| Linux | ChaCha20-Poly1305 resumed | 920.5 | 885.5 | -3.53% |

## Heap use

Each cell gives Rustls / DeadSync. The separate allocator build measures the client thread over four connections after warmup. Counts and bytes are per connection. Growth sums positive reallocation deltas. Peak is the largest live byte increase over the batch. All batches ended with zero net live bytes. These counters exclude native AWS-LC and stack storage.

| Platform | Suite and handshake | Allocations | Bytes | Reallocations | Growth B | Peak B |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Windows | AES-128-GCM full | 112 / 5 | 30,740 / 7,508 | 8.75 / 0 | 2,859 / 0 | 12,537 / 7,427 |
| Windows | AES-128-GCM resumed | 118 / 5 | 29,849 / 7,514 | 16 / 0 | 5,737 / 0 | 12,403 / 7,401 |
| Windows | AES-256-GCM full | 112 / 5 | 31,044 / 7,508 | 8.25 / 0 | 2,819.5 / 0 | 12,537 / 7,427 |
| Windows | AES-256-GCM resumed | 118 / 5 | 30,249 / 7,514 | 15.5 / 0 | 5,696 / 0 | 12,451 / 7,401 |
| Windows | ChaCha20-Poly1305 full | 112 / 5 | 30,708 / 7,508 | 8.5 / 0 | 2,838 / 0 | 12,537 / 7,427 |
| Windows | ChaCha20-Poly1305 resumed | 118 / 5 | 29,817 / 7,514 | 16 / 0 | 5,763 / 0 | 12,403 / 7,401 |
| Linux | AES-128-GCM full | 112 / 5 | 30,744 / 7,508 | 8.75 / 0 | 2,819 / 0 | 12,537 / 7,427 |
| Linux | AES-128-GCM resumed | 118 / 5 | 29,853 / 7,514 | 15 / 0 | 5,668 / 0 | 12,403 / 7,401 |
| Linux | AES-256-GCM full | 112 / 5 | 31,048 / 7,508 | 8.5 / 0 | 2,839.5 / 0 | 12,537 / 7,427 |
| Linux | AES-256-GCM resumed | 118 / 5 | 30,253 / 7,514 | 15 / 0 | 5,563 / 0 | 12,451 / 7,401 |
| Linux | ChaCha20-Poly1305 full | 112 / 5 | 30,712 / 7,508 | 8.5 / 0 | 2,836 / 0 | 12,537 / 7,427 |
| Linux | ChaCha20-Poly1305 resumed | 118 / 5 | 29,821 / 7,514 | 16 / 0 | 5,709 / 0 | 12,403 / 7,401 |

The receive buffer starts at 4 KiB and grows for larger records. Certificate and CertificateVerify parsing reuse the two hello buffers. The zero growth result applies to this chain and echo size. Longer chains and larger application records can grow those buffers.

## Optimization and validation

The first Linux measurements showed a regression. The client now generates X25519 public shares with a 24 KiB read-only Edwards base point table. It scans every entry in each row. Tests reconstruct all entries and compare the fixed-base result with the Montgomery ladder. Peer agreement retains the ladder. BMI2 and AVX2 dispatch is guarded by runtime feature checks. The ML-KEM exchange keeps its public matrix and secret polynomials until completing the exchange, saving a second expansion at the cost of 6,112 additional bytes of temporary state. This cost also affects the boxed Rustls component adapter. The independent stream keeps that state on the stack. Four-way SHAKE128 expansion is shared with ML-DSA.

The [interoperability fixture](../../tools/tls-reference/hello_peer.rs) runs with a Rustls server and temporary RSA, ECDSA, Ed25519 and ML-DSA certificates. It exercises fragmented handshakes, short reads and writes, full and resumed sessions, HelloRetryRequest during both initial and resumed connections, declined tickets, key changes in both directions, application data across record boundaries and close_notify. It checks rejection of untrusted names and roots, altered transcripts, truncated handshakes and invalid authentication tags. See [RFC 8446 record framing](https://www.rfc-editor.org/rfc/rfc8446.html#section-5.1) and [post-handshake messages](https://www.rfc-editor.org/rfc/rfc8446.html#section-4.6).

Broader CPU support, production transport integration and full parity checks remain open. The isolated Windows 7 target tests ran on Windows 11. macOS and FreeBSD x86-64 were cross-built only. The portable cryptographic components also cross-compiled for Windows x86, Windows ARM64 and macOS ARM64. These tests do not establish side-channel safety or production readiness.

The final run passed 147 tests across deadlib-net, deadlib-hash and deadlib-random, plus 99 isolated tests on each of the Windows 7 target and Linux x86-64 builds. Both platforms used eight certificate fixtures in the interoperability run.

## Reproduction

```powershell
cargo test --locked --offline -p deadlib-net -p deadlib-hash -p deadlib-random
py tools/tls-reference/run.py --hello
py tools/tls-reference/run.py --handshake --pairs 192
```

On Linux use python3 in place of py. Raw CSV and summary files go under target/tls-check/handshake unless TLS_REFERENCE_TARGET overrides the output directory.
