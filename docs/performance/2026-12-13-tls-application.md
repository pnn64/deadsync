# Native TLS in the DeadSync application

> This report predates the removal of the TLS feature flags. See the [production configuration and release checks](2026-12-15-tls-production.md) for current commands.

The [root manifest](../../Cargo.toml) forwards the TLS choice through the shell, updater, online services and themes. Cargo combines features from every dependency path. The default remains Rustls, including when both features are enabled. The native-only build disables defaults and selects native-tls. The [architecture test](../../tests/architecture_boundaries.rs) checks the selected deadlib-net features and the absence of Rustls and AWS-LC in the native application graph.

The [compatibility update](2026-12-14-tls-compatibility.md) supersedes earlier notes on retry groups and zero-lifetime tickets. The [handshake timing results](2026-12-14-tls-deferred.md) cover first I/O, interrupted ServerHello reads and remaining migration issues.

## Building the candidate

```powershell
cargo build --locked --release -p deadsync --bin deadsync --no-default-features --features native-tls --target-dir target/native-tls
cargo +nightly build '-Zbuild-std=std,panic_abort' --locked --release --target x86_64-win7-windows-msvc -p deadsync --bin deadsync --no-default-features --features native-tls --target-dir target/native-tls-win7
scripts/check-win7-imports.ps1 -Path target/native-tls-win7/x86_64-win7-windows-msvc/release/deadsync.exe
```

These builds keep opt-level 3, LTO and the normal release panic strategy. This feature is for validation. The record layer now supports [AES-GCM](2026-12-13-tls-software-aes.md) and [ChaCha20-Poly1305](2026-12-13-tls-older-cpus.md) on baseline x86-64. Older instruction sets were exercised using CPU feature masks on the test host. See the [32-bit x86 and ARM64 results](2026-12-13-tls-ports.md) for additional builds, wire comparisons and timing coverage. Broader compatibility checks and independent cryptographic review remain open. The [native TLS configuration and diagnostic checks](2026-12-13-tls-configuration.md) cover custom trust, SNI, ALPN, resumption and client handshake logging. The [alert comparisons](2026-12-13-tls-alerts.md) cover warnings, shutdown, error messages and replies to malformed records. See [key updates and renegotiation](2026-12-13-tls-updates.md) for traffic-key changes and partial writes. The [record rejection tests](2026-12-13-tls-rejections.md) cover malformed headers, authentication failures and record sizes.

See the [session ticket results](2026-12-13-tls-tickets.md) for resumption, cache eviction and the zero-lifetime compatibility decision.

The [key exchange results](2026-12-13-tls-hints.md) cover reconnects without tickets, group changes and interrupted handshakes.

The [multi-host session cache results](2026-12-13-tls-hosts.md) cover eviction after successful and interrupted connections and tickets arriving on older streams.

The [TLS 1.2 renewal results](2026-12-13-tls-renewal.md) cover ticket expiry, failed writes and buffer reuse.

The [client certificate request results](2026-12-13-tls-certificate-requests.md) cover optional and required authentication, signature lists, alerts and memory use with large requests.

The [ALPN comparisons](2026-12-13-tls-alpn.md) cover protocol changes on reconnect, fragmented offers, rejection alerts and the cost of selecting the last offered name.

The [server certificate results](2026-12-13-tls-server-certificates.md) compare chain handling, diagnostics, peer alerts and memory use on successful and rejected connections.

The [certificate policy results](2026-12-13-tls-certificate-policy.md) cover extended key usage, name constraints, path length and selection between alternate issuers.

The [server signature results](2026-12-13-tls-server-proofs.md) cover invalid handshake proofs, damaged certificate signatures, reversed dates and certificate encoding errors.

The [signature scheme comparisons](2026-12-13-tls-signature-schemes.md) cover incompatible keys, legacy schemes, malformed signature fields and their alerts.

The [Finished comparisons](2026-12-14-tls-finished.md) cover server verification failures, alert encryption and session reuse after a rejection.

The [certificate framing comparisons](2026-12-14-tls-certificate-framing.md) cover certificate lists, entry extensions and stapled OCSP status responses.

The [CertificateRequest framing results](2026-12-14-tls-request-framing.md) cover malformed requests, duplicate extensions and borrowing large authority lists.

The [TLS 1.2 key exchange comparisons](2026-12-14-tls-keyshare.md) cover signed parameters, group selection, public key rejection and ServerHelloDone framing.

The [TLS 1.3 key share comparisons](2026-12-14-tls-keyshare13.md) cover ServerHello framing, group changes on retry and the plaintext alerts sent when agreement fails.

The [TLS 1.3 retry results](2026-12-14-tls-retry.md) cover cookie echo, fragmented ClientHello messages, changes to the negotiated suite and OpenSSL stateless handshakes.

The [TLS 1.3 ticket selection comparisons](2026-12-14-tls-selection.md) cover invalid server selections, hash changes on retry and the alerts returned by both clients.

The [ServerHello negotiation results](2026-12-14-tls-negotiation.md) cover TLS 1.2 and 1.3 version and suite checks, downgrade markers, resumption settings and extension framing.

The [TLS 1.3 EncryptedExtensions results](2026-12-14-tls-encrypted.md) cover offer checks after retries, error precedence and authenticated rejection alerts.

The [TLS 1.2 resumption results](2026-12-14-tls-resumption.md) cover changed session parameters, ticket decoding, alert encryption and reconnects after rejected renewals.

The [TLS 1.2 ChangeCipherSpec results](2026-12-14-tls-ccs.md) cover record ordering, fragmented messages and the alerts sent before and after the client changes write keys.

The [post-handshake results](2026-12-14-tls-post.md) cover encrypted alerts on established connections, ticket processing, coalesced messages and fragmented reads.

The [handshake ordering results](2026-12-14-tls-ordering.md) cover unexpected messages before and after a retry, optional certificate messages and both server Finished messages.

The [unexpected ClientHello checks](2026-12-14-tls-misplaced.md) cover extension decoding and alert selection before and after a retry and on established connections.

The [handshake buffering checks](2026-12-14-tls-bounds.md) cover wire size limits, split headers, coalesced messages and encrypted record overhead.

The [large handshake measurements](2026-12-14-tls-join.md) cover the effect of streaming cleartext fragments and reusing the receive buffer.

The [header measurements](2026-12-14-tls-reader.md) cover deferred error construction, incomplete records and the repeat timings for the streaming reader.

The [multi-record write results](2026-12-14-tls-writes.md) cover write counts, paused sockets, key updates and the cost of buffering up to 64 KiB.

The [write error comparisons](2026-12-14-tls-write-errors.md) cover accepted plaintext, buffered reads and recovery after a failed socket write or flush.

## Dependency graph

Counts are distinct package names in the locked normal and build graphs for the deadsync package. They exclude test dependencies, the standard library and the separate reference tool. The native build has three external packages from the two retained projects, rssp, rssp-core and null-or-die-core. All other entries come from the workspace. The 18 removed entries include the local log adapter used by Rustls.

| Target | Default | Native |
| --- | ---: | ---: |
| Windows x64 | 108 | 90 |
| Windows 7 x64 | 105 | 87 |
| Linux x86-64 | 110 | 92 |
| FreeBSD x86-64 | 107 | 89 |
| macOS x86-64 | 108 | 90 |

## Persistent connection costs

The [application comparison](../../tools/tls-reference/applications.rs) uses separate loopback sockets and the same Rustls 0.23.49 server on another thread. Each HTTPS operation uses the actual HttpAgent pool, fetches an 11-byte JSON body and checks the bytes. Each WSS operation sends a masked IRC PONG text frame through the WebSocket client and reads the next PING. The peer validates each mask and payload. The test accepts one connection per client. Setup, TLS handshakes and the HTTP upgrade happen before measurement. See the [transport comparison](2026-12-13-tls-transport.md) for connection costs.

The client used a Xeon E5-2696 v4. The release comparison used fat LTO, opt-level 3 and one codegen unit. Each row gives median cycles and elapsed microseconds per operation over 96 paired batches of 32 operations with alternating order. Changes are median paired ratios minus one. The cycle change stayed negative in each half of every run. Windows counts scheduled thread cycles. Linux under WSL counts user-space hardware cycles with perf_event_open on CPUs 8 through 31. Compare clients within an OS. Elapsed time includes server work and waits. These loopback measurements do not predict internet latency.

| Platform | TLS and workload | Rustls cycles | Native cycles | Cycle change | Rustls us | Native us | Time change |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows | 1.2 HTTPS | 151,808 | 145,155 | -4.64% | 104.44 | 102.33 | -2.44% |
| Windows | 1.2 WSS | 133,998 | 123,482 | -8.02% | 92.48 | 88.20 | -5.08% |
| Windows | 1.3 HTTPS | 153,684 | 145,666 | -5.53% | 104.74 | 101.02 | -3.53% |
| Windows | 1.3 WSS | 132,122 | 123,994 | -6.37% | 91.66 | 87.80 | -4.23% |
| Linux | 1.2 HTTPS | 32,982 | 25,873 | -20.98% | 166.99 | 165.56 | -1.15% |
| Linux | 1.2 WSS | 22,642 | 14,034 | -38.83% | 163.74 | 163.41 | -1.10% |
| Linux | 1.3 HTTPS | 33,791 | 26,390 | -22.23% | 171.29 | 170.18 | -1.28% |
| Linux | 1.3 WSS | 22,025 | 13,336 | -38.92% | 162.08 | 158.11 | -3.13% |

## Rust heap

Each cell gives Rustls / native. A separate allocator build measures the client thread after warmup. Counts and bytes are per operation. Growth sums positive reallocation deltas. Peak is the largest live byte increase over 32 operations. All batches ended with zero net live bytes. This excludes stack space and allocations made outside the Rust allocator. Longer messages and new connections can allocate additional storage.

| Platform | TLS and workload | Allocations | Bytes | Reallocations | Growth B | Peak B |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Windows | 1.2 HTTPS | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 | 796 / 796 |
| Windows | 1.2 WSS | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 | 56 / 0 |
| Windows | 1.3 HTTPS | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 | 796 / 796 |
| Windows | 1.3 WSS | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 | 49 / 0 |
| Linux | 1.2 HTTPS | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 | 796 / 796 |
| Linux | 1.2 WSS | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 | 56 / 0 |
| Linux | 1.3 HTTPS | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 | 796 / 796 |
| Linux | 1.3 WSS | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 | 49 / 0 |

## Verification

The native application passed cargo check for all five x86-64 targets above. Both Windows release executables linked with the original optimization settings. The Windows 7 startup import check passed with 17 DLL imports. The game was not launched and Windows 7 runtime compatibility remains unverified.

The shell suite passed 480 tests, including all five Workshop tests, and ignored 12. The judgment atlas test expected 336 by 336 pixels and found 168 by 168 with both TLS providers. The architecture suite passed 266 tests including the TLS dependency check. Two notefield checks failed. Both also failed with the test source from HEAD against the same workspace.

The native online and updater library runs passed 566 and 187 tests respectively. The live anonymous chat test remained ignored. An opt-in handshake test used the shipped roots and fresh connections to api.github.com, github.com, irc-ws.chat.twitch.tv, api.arrowcloud.dance and stepmaniaonline.net. Both clients completed all five handshakes on Windows. The test sent no HTTP requests, account information or chat messages. The timed workload used only local peers.

```powershell
cargo tree --locked --offline -p deadsync --edges normal,build --no-default-features --features native-tls
cargo test --locked --offline -p deadsync-online -p deadsync-updater --lib --no-default-features --features native-tls
py tools/tls-reference/run.py --applications --require-candidate --pairs 96
```

Run the following separately on an internet-connected machine to check the public TLS endpoints.

```powershell
cargo test --locked --offline --manifest-path tools/tls-reference/Cargo.toml --target-dir target/tls-check --no-default-features --features comparison --bin tls-reference service_handshakes -- --ignored --nocapture
```
