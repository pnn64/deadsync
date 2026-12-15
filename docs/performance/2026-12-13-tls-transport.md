# Independent TLS transport comparison

See the [application build and persistent connection measurements](2026-12-13-tls-application.md) for the next step, including the complete native dependency graph and public service handshake checks.

The [native connector](../../crates/deadlib-net/src/tls/client/connector.rs) now runs through the [HTTP transport](../../crates/deadlib-net/src/http/transport.rs) and [WebSocket upgrade](../../crates/deadlib-net/src/websocket.rs). On x86-64, building deadlib-net with default features disabled and native-tls enabled removes Rustls and AWS-LC from its runtime graph. Cargo reports only deadlib-compress, deadlib-hash, deadlib-log, deadlib-random, deadlib-serialize, deadlib-text and deadlib-websocket. The application still defaults to Rustls. The comparison executable uses Rustls for the reference client and server.

## Compatibility

The [loopback checks](../../tools/tls-reference/checks.rs) compare independent client implementations for TLS 1.2 and 1.3 with RSA-2048 and ECDSA P-256 leaves. The peer checks full and resumed handshakes, negotiated protocol and suite, DNS SNI, absent SNI for IP addresses and the absence of ALPN. Transfers cross record boundaries. The test compares error kinds and text for a wrong hostname, unknown CA, truncation and polling timeout. A nonblocking read, a timeout and a later successful read use the same connection. No test CA is installed on the host.

The native HTTP agent reuses a single connection for two requests and performs HTTPS through an HTTPS CONNECT proxy with a second TLS layer. The WebSocket checks cover acceptance with a test anchor, rejection under the default roots, the underlying TCP address, an immediate text frame and a close handshake. These are local fixtures for the networking code used by the lobby and Twitch. No live Twitch session was used.

Sessions are separated by host and connector. The connector bounds the cache at 32 host entries, with up to eight TLS 1.3 tickets per host. The first ticket reserves the ring capacity. A socket that blocks during a write retains unsent ciphertext so a retry uses the same encrypted record. Tests pause within a record and between handshake fragments.

## Client cycles and elapsed time

The [comparison](../../tools/tls-reference/bench.rs) uses Rustls 0.23.49 with AWS-LC, an ECDSA P-256 leaf and pinned roots plus the temporary CA. Both peers selected AES-256-GCM. The server runs on another thread. Full and resumed rows cover TCP setup, TLS, a one-byte echo and teardown. Each established connection row covers writing, flushing and reading an echo of the specified size after warmup. Configuration, cache priming and certificate generation are outside the timings.

The machine was a Xeon E5-2696 v4. Builds use opt-level 3, fat LTO, one codegen unit and panic abort. Each row gives the median of 96 alternating paired batches, four connections or 32 echoes per batch. Changes are median paired ratios minus one. The cycle change stayed negative in both halves of every run. Windows counts scheduled thread cycles. Linux under WSL counts user-space cycles with perf_event_open on CPUs 8 through 31. Compare the clients within each OS. Elapsed microseconds include socket waits and server scheduling.

| Platform | Workload | Rustls cycles | Native cycles | Cycle change | Rustls us | Native us | Time change |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows | TLS 1.2 full | 10,225,161 | 2,615,425 | -74.07% | 7,919.73 | 4,390.39 | -44.25% |
| Windows | TLS 1.2 resumed | 3,226,101 | 1,384,414 | -57.23% | 1,595.75 | 747.45 | -53.46% |
| Windows | TLS 1.2 64 B | 132,832 | 121,980 | -8.47% | 92.06 | 87.94 | -4.61% |
| Windows | TLS 1.2 16 KiB | 218,149 | 170,569 | -21.80% | 159.26 | 139.38 | -12.34% |
| Windows | TLS 1.3 full | 4,605,110 | 2,225,456 | -51.74% | 2,807.10 | 1,729.88 | -38.50% |
| Windows | TLS 1.3 resumed | 2,674,526 | 1,744,257 | -34.74% | 1,889.17 | 1,446.54 | -23.34% |
| Windows | TLS 1.3 64 B | 133,219 | 122,080 | -8.19% | 94.06 | 90.16 | -4.40% |
| Windows | TLS 1.3 16 KiB | 210,514 | 171,200 | -18.42% | 156.53 | 136.75 | -12.31% |
| Linux | TLS 1.2 full | 1,956,223 | 1,792,836 | -8.37% | 1,806.00 | 1,762.65 | -3.04% |
| Linux | TLS 1.2 resumed | 554,617 | 428,633 | -22.94% | 702.76 | 652.18 | -7.40% |
| Linux | TLS 1.2 64 B | 19,890 | 10,664 | -45.78% | 167.07 | 162.60 | -2.11% |
| Linux | TLS 1.2 16 KiB | 76,328 | 53,477 | -30.05% | 222.57 | 209.84 | -5.30% |
| Linux | TLS 1.3 full | 1,398,815 | 1,232,886 | -11.55% | 1,295.42 | 1,229.69 | -5.52% |
| Linux | TLS 1.3 resumed | 703,840 | 633,991 | -10.16% | 968.38 | 923.78 | -4.22% |
| Linux | TLS 1.3 64 B | 18,673 | 10,000 | -46.70% | 159.15 | 153.24 | -3.56% |
| Linux | TLS 1.3 16 KiB | 74,000 | 51,533 | -30.28% | 214.17 | 203.51 | -4.96% |

## Rust heap

Each cell gives Rustls / native. A separate allocator build measures the client thread. Counts, bytes and positive reallocation growth are per operation. Live delta and peak are bytes over the whole batch. Fill batches cover the first eight resumptions after priming. Other batches cover 32 operations. Native AWS-LC storage and stack memory are excluded. The zero-growth result applies to these fixtures. A larger chain, the first large response or a blocked write can require more buffer space.

| Platform | Workload | Allocations | Bytes | Reallocations | Growth B | Live delta B | Peak B |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows | TLS 1.2 full | 90 / 4 | 26,823.5 / 7,728 | 13.53 / 0 | 3,205.12 / 0 | 0 / 0 | 12,443 / 6,528 |
| Windows | TLS 1.2 resumed fill | 69 / 4 | 22,904 / 7,728 | 8.5 / 0 | 2,798 / 0 | 0 / 0 | 12,495 / 6,528 |
| Windows | TLS 1.2 resumed | 69 / 4 | 22,904 / 7,728 | 8.56 / 0 | 2,783.06 / 0 | 0 / 0 | 12,495 / 6,528 |
| Windows | TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| Windows | TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| Windows | TLS 1.3 full | 116 / 5 | 31,238.06 / 8,635 | 8.41 / 0 | 2,819.38 / 0 | 0 / 0 | 13,563 / 7,354 |
| Windows | TLS 1.3 resumed fill | 124 / 7 | 30,614 / 8,737 | 15.5 / 0 | 5,635 / 0 | 3,768 / 192 | 17,245 / 7,584 |
| Windows | TLS 1.3 resumed | 124 / 7 | 30,614 / 8,737 | 15.06 / 0 | 5,607.25 / 0 | 0 / 0 | 13,477 / 7,392 |
| Windows | TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| Windows | TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| Linux | TLS 1.2 full | 90 / 4 | 26,820.88 / 7,712 | 13.47 / 0 | 3,189.94 / 0 | 0 / 0 | 12,443 / 6,528 |
| Linux | TLS 1.2 resumed fill | 69 / 4 | 22,902 / 7,712 | 8.62 / 0 | 2,818.5 / 0 | 0 / 0 | 12,495 / 6,528 |
| Linux | TLS 1.2 resumed | 69 / 4 | 22,902 / 7,712 | 8.34 / 0 | 2,769.44 / 0 | 0 / 0 | 12,495 / 6,528 |
| Linux | TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| Linux | TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| Linux | TLS 1.3 full | 116 / 5 | 31,234.97 / 8,619 | 8.69 / 0 | 2,847.12 / 0 | 0 / 0 | 13,563 / 7,354 |
| Linux | TLS 1.3 resumed fill | 124 / 7 | 30,611 / 8,721 | 14.25 / 0 | 5,520 / 0 | 3,762 / 192 | 17,239 / 7,584 |
| Linux | TLS 1.3 resumed | 124 / 7 | 30,611 / 8,721 | 14.88 / 0 | 5,594.38 / 0 | 0 / 0 | 13,477 / 7,392 |
| Linux | TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| Linux | TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |

## Scope and reproduction

The default build passed 156 tests across deadlib-net, deadlib-hash and deadlib-random. Native-only deadlib-net passed 134 tests on Windows and 132 library tests targeting Windows 7 x64 on a Windows 11 host. The Windows 7 release library also built with the workspace release profile. The target test harness used unwind and disabled LTO. Linux x86-64 passed 108 isolated TLS tests. Native-only macOS and FreeBSD x86-64 builds were checked at compile time.

The comparison covers the default client policy on this CPU. See the [native configuration and diagnostics](2026-12-13-tls-configuration.md) for private roots, protocol selection and session policy. The default Rustls feature preserves the original public API and logging. Other CPU architectures, older x86-64 instruction sets, live service interoperability, remaining diagnostic and configuration differences and independent security review still need validation before changing the application default.

```powershell
cargo tree --locked --offline -p deadlib-net --no-default-features --features native-tls --edges normal
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --native-only --pairs 96
py tools/tls-reference/run.py --hello
```

Use python3 on Linux. The full comparison writes cycles.csv, allocations.csv and summary.md under target/tls-check unless TLS_REFERENCE_TARGET overrides the directory.
