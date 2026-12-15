# TLS 1.2 session ticket renewal

The [native TLS 1.2 client](../../crates/deadlib-net/src/tls/client/tls12.rs) now saves a renewal immediately after verifying the server's Finished message. The ticket's lifetime starts at that point. A failed write of the client's Finished still returns an error to the caller, but the next connection can use the new ticket.

The client borrows the ticket bytes from the handshake buffer until authentication succeeds. It reads Finished into the other existing buffer. When replacing a ticket, it can reuse an equal-sized allocation if it owns the only reference. Another handshake can keep using its own copy of the old ticket. An empty replacement preserves the previous ticket on resumption.

## Behavior

The [comparison suite](../../tools/tls-reference/renewal.rs) runs a Rustls server in memory and observes the ticket offered by each client, the server's handshake kind and the client's I/O error kind. The server disables session ID storage to isolate tickets. Before this change two of the 17 observations differed from Rustls.

- After a failed final write the native client offered its previous ticket. Rustls offered the newly authenticated ticket.
- The peer issued a one-second ticket and delayed the remaining server messages for 2.1 seconds. The native client discarded the ticket on the next connection and performed a full handshake. Rustls resumed. A separate ticket authenticated before the delay expired on both clients.

The test also covers empty tickets, zero and maximum lifetime hints, a change of server ticket keys, and an invalid authentication tag on a resumed server Finished. Unit tests cover the seven-day lifetime cap, inclusive expiry boundary, clock arithmetic and buffer reuse when another handshake holds the old ticket.

All 17 comparisons matched for RSA, ECDSA P-256, ECDSA P-384, ECDSA P-521 and Ed25519 certificates. The reproduction command runs RSA and ECDSA P-256. The remaining cases used the same release executable with additional local fixtures.

## Performance

The [release benchmark](../../tools/tls-reference/bench.rs) used a Windows x64 host with an Intel Xeon E5-2696 v4, Rustls 0.23.49 with AWS-LC, optimization level 3, fat LTO and one codegen unit. The loopback ECDSA server ran on another thread. Timings show median client-thread cycles per operation and the median paired ratio minus one across 96 alternating pairs. Each timed batch included four connections with a one-byte round trip or 32 round trips over an established connection.

For the four ticket workloads each client first completed a full handshake to obtain a ticket. The server checked that every subsequent handshake resumed. The first three cases renew the ticket each time. In the fourth, the server returns an empty ticket and the client keeps its previous one. The ordinary TLS 1.2 resumed row uses session IDs.

Heap columns show **Rustls / native**. The instrumented build counts calls through the Rust global allocator on the client thread. Allocations internal to C libraries are outside these counters. Counts, allocation bytes and positive reallocation growth are per operation. Net live and peak bytes cover the batch of 32 operations. The two cache fill rows measure eight connections after priming a single host.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,587,638 | 2,803,975 | -73.48% |
| TLS 1.2 resumed | 3,349,845 | 1,522,068 | -54.71% |
| TLS 1.2 64 B | 135,342 | 125,839 | -7.00% |
| TLS 1.2 16 KiB | 217,230 | 171,292 | -20.86% |
| Renew, AES-128-GCM | 3,359,640 | 1,522,424 | -54.61% |
| Renew, AES-256-GCM | 3,456,823 | 1,606,109 | -53.49% |
| Renew, ChaCha20-Poly1305 | 3,418,026 | 1,611,679 | -53.01% |
| Empty ticket, AES-128-GCM | 3,415,393 | 1,597,741 | -53.36% |
| TLS 1.3 full | 4,909,803 | 2,489,459 | -49.04% |
| TLS 1.3 resumed | 2,826,721 | 1,873,871 | -33.87% |
| TLS 1.3 64 B | 131,998 | 124,350 | -5.97% |
| TLS 1.3 16 KiB | 216,798 | 181,537 | -15.81% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,818.94 / 7,760 | 13.66 / 0 | 3,218.69 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,900 / 7,760 | 8.25 / 0 | 2,793 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,900 / 7,760 | 8.44 / 0 | 2,789.62 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| Renew, AES-128-GCM | 72 / 4 | 24,044 / 7,920 | 9.31 / 0 | 3,022.62 / 0 | 0 / 0 | 12,655 / 6,688 |
| Renew, AES-256-GCM | 72 / 4 | 24,108 / 7,920 | 9.09 / 0 | 2,958.75 / 0 | 0 / 0 | 12,655 / 6,688 |
| Renew, ChaCha20-Poly1305 | 72 / 4 | 24,100 / 7,920 | 9.03 / 0 | 2,935.38 / 0 | 0 / 0 | 12,655 / 6,688 |
| Empty ticket, AES-128-GCM | 71 / 4 | 23,884 / 7,920 | 9.34 / 0 | 3,010.69 / 0 | 0 / 0 | 12,655 / 6,688 |
| TLS 1.3 full | 116 / 5 | 31,231.75 / 8,667 | 8.47 / 0 | 2,817.81 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 5 | 30,608 / 8,705 | 15.25 / 0 | 5,606.5 / 0 | 3,756 / 0 | 17,233 / 7,392 |
| TLS 1.3 resumed | 124 / 5 | 30,608 / 8,705 | 15.12 / 0 | 5,603.38 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --renewal --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::client::
}
```

The Windows 7 x86 and x64 test binaries ran on the Windows development host. Windows 7 runtime behavior and timing remain unverified. The [application](2026-12-13-tls-application.md) still defaults to Rustls. Broader interoperability testing and independent cryptographic review remain open.
