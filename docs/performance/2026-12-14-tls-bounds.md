# TLS handshake buffering limits

The [native reader](../../crates/deadlib-net/src/tls/client/wire.rs) now tracks how many wire bytes belong to the handshake messages it is still processing. This matches the limits observed with the pinned Rustls 0.23.49 client while keeping the native client's compact receive buffer.

## Behavior

| Condition | Observed outcome |
| --- | --- |
| Handshake body length above 65,535 | HandshakePayloadTooLarge without a reply, even for a split header |
| Another oversized handshake header later in the same record | The length error takes precedence over processing earlier messages |
| A fragmented handshake needs more than 65,535 wire bytes | The reader stops at byte 65,535 with an InvalidData error saying 'message buffer full' and sends no alert |
| The input ends before reaching the limit | A short read can still report EOF |
| Cleartext record payload from 16,385 to 18,431 bytes | The outer record reader passes the payload to the message decoder. It rejects 18,432 bytes with MessageTooLarge. |

The authenticated plaintext limit remains 16,384 bytes. The budget counts every record header, authentication tag and explicit nonce, plus any earlier messages that share a retained record. For example, four cleartext records can carry a 65,511-byte body and its four-byte handshake header. Five TLS 1.2 AES-GCM records can carry a 65,386-byte body. Five TLS 1.3 records without padding can carry a 65,421-byte body.

A paused read keeps its count. The first record of a new message starts a fresh count once all earlier messages have been consumed. The reader scans any remaining headers in a record once, without building a list of message offsets. Two [unit tests](../../crates/deadlib-net/src/tls/client/tests.rs) check pause and resume, reset, a shared leading message, a one-byte overrun and error precedence across record boundaries.

## Comparison

The [local suite](../../tools/tls-reference/keyshare13/bounds.rs) ran with P-256, RSA, P-384, P-521 and Ed25519 certificates. All 1,960 comparisons passed across the five fixtures.

- Each run compared 62 cleartext inputs with and without a P-256 retry under 16 KiB and seven-byte read limits. These 248 checks repeat independently of certificate choice. They compare I/O errors, full diagnostics, ClientHello counts and alert bytes. For a full buffer the peer also verifies exactly how many bytes the client read.
- Each run compared 144 encrypted inputs after TLS 1.2 and 1.3 handshakes with AES-128-GCM, AES-256-GCM and ChaCha20-Poly1305. The local peer checked the client error and the presence or absence of an authenticated alert. The test server can queue the entire flight including encryption overhead.

## Performance

Windows x64 release builds used optimization level 3, fat LTO and one codegen unit. Each workload used 96 alternating pairs against Rustls 0.23.49 with AWS-LC. Cycles are per-operation medians on the client thread. Changes are medians of paired ratios minus one. The repeat used the same executable with a fresh P-256 certificate. Other builds ran concurrently. Every workload had lower native median cycles in both halves of each run.

The six rejection workloads use an in-memory peer and include generating the client's own ClientHello, processing the peer message and any alert write. Each timed sample covers four attempts. The eight successful controls measure loopback handshakes and application echoes.

| Workload | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| Oversized handshake header | 1,961,946 | 272,125 | -86.52% | -86.26% |
| Header split across two records | 1,971,466 | 256,925 | -87.04% | -86.77% |
| Oversized header after Finished | 1,860,976 | 240,407 | -86.80% | -86.23% |
| 65,535 wire bytes | 1,877,740 | 251,684 | -86.42% | -85.96% |
| 65,536 wire bytes | 1,949,078 | 267,900 | -86.25% | -86.30% |
| 4 KiB fragments | 1,905,644 | 271,714 | -86.04% | -85.90% |
| TLS 1.3 full handshake | 4,650,272 | 2,228,446 | -52.00% | -51.84% |
| TLS 1.3 resumed handshake | 2,551,386 | 1,633,958 | -36.45% | -32.75% |
| TLS 1.2 full handshake | 10,618,258 | 2,832,318 | -73.26% | -73.73% |
| TLS 1.2 resumed handshake | 3,450,513 | 1,602,296 | -53.51% | -54.57% |
| TLS 1.2 echo, 64 B | 134,698 | 125,561 | -6.47% | -7.36% |
| TLS 1.2 echo, 16 KiB | 218,797 | 173,151 | -19.88% | -21.17% |
| TLS 1.3 echo, 64 B | 134,066 | 126,281 | -6.80% | -5.94% |
| TLS 1.3 echo, 16 KiB | 221,307 | 183,180 | -18.01% | -17.92% |

## Heap use

A [follow-up measurement](2026-12-14-tls-join.md) covers the changes to large message assembly. The figures below describe the earlier reader.

Native used five or six allocations per attempt across the six new cases. Reallocation growth was zero for the short headers, 4,096 bytes with 4 KiB fragments and 12,317 bytes with 16 KiB fragments. The eight successful controls had zero native growth.

Peak Rust heap use rose above Rustls in the three large cases. The native reader keeps a separate record buffer while reserving the declared message length once. At the 65,535-byte boundary it peaked at 84,056 bytes compared with 72,863 for Rustls. The native reader retains neither allocation after the failed connection.

Each cell gives Rustls / native. A separate build counted Rust allocations on the client thread. Internal C allocations by AWS-LC are outside the counters. Growth counts only increases in allocation size during reallocation. Live deltas and peaks cover the whole batch. Bytes/op counts initial allocation sizes separately from growth.

| Workload | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B | Peak B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Oversized handshake header | 35 / 5 | 19,148 / 6,265 | 7.69 / 0 | 2,804.31 / 0 | 0 / 0 | 11,419 / 6,265 |
| Header split across two records | 35 / 6 | 19,148 / 6,273 | 7.62 / 0 | 2,783.88 / 0 | 0 / 0 | 11,419 / 6,273 |
| Oversized header after Finished | 35 / 6 | 19,148 / 6,281 | 7.66 / 0 | 2,797.75 / 0 | 0 / 0 | 11,419 / 6,281 |
| 65,535 wire bytes | 39 / 5 | 19,171 / 71,739 | 11.53 / 1 | 64,218.12 / 12,317 | 0 / 0 | 72,863 / 84,056 |
| 65,536 wire bytes | 36 / 6 | 19,127 / 71,743 | 11.56 / 1 | 64,223.62 / 12,317 | 0 / 0 | 72,942 / 84,060 |
| 4 KiB fragments | 36 / 6 | 19,127 / 71,731 | 11.38 / 1 | 64,207.62 / 4,096 | 0 / 0 | 72,942 / 75,827 |
| TLS 1.3 full handshake | 116 / 4 | 31,235 / 8,570 | 8.56 / 0 | 2,831.12 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 resumed handshake | 124 / 4 | 30,611 / 8,608 | 15.38 / 0 | 5,641.62 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.2 full handshake | 90 / 4 | 26,821.19 / 7,744 | 13.47 / 0 | 3,193.75 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 resumed handshake | 69 / 4 | 22,902 / 7,744 | 8.50 / 0 | 2,799.25 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 echo, 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 echo, 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.3 echo, 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 echo, 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |

## Validation and reproduction

The native networking crate passed 205 tests. The default and combined feature builds passed 206 each. The native online and updater libraries passed 753 tests with one live test ignored. Windows 7 x64 and x86 targets passed 202 and 198 library tests on the development host. Actual Windows 7 execution remains unverified. Compile checks passed for Windows x86 and ARM64, Linux and macOS x64 and ARM64, and FreeBSD x64.

Additional P-256 and RSA runs covered the shared parser and alert paths, including [unexpected ClientHello messages](2026-12-14-tls-misplaced.md), ServerHello negotiation, retries, encrypted extensions, key shares, client certificate requests, ChangeCipherSpec, resumption and [post-handshake messages](2026-12-14-tls-post.md). These checks cover the listed inputs and do not establish complete parity.

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The native build has no third-party TLS dependencies. Existing differences in [ticket lifetime](2026-12-13-tls-tickets.md) and [retry groups](2026-12-14-tls-retry.md) remain.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --native-only --require-candidate --bounds --pairs 96
```
