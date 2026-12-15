# TLS 1.3 session ticket selection

The [native ServerHello parser](../../crates/deadlib-net/src/tls/hello/server.rs) used to return a generic PSK error without sending an alert. It now decodes the complete selection before deciding whether the server was allowed to select a ticket. The [ClientHello encoder](../../crates/deadlib-net/src/tls/hello/client.rs) and parser use the same rule for withdrawing a ticket when a retry changes the hash.

## Wire behavior

The [comparison suite](../../tools/tls-reference/keyshare13/selection.rs) ran 68 cases with an RSA certificate and the same 68 with a P-256 certificate. Both clients agreed on the I/O error kind, exact diagnostic, stage of rejection and complete fatal alert in all 136 comparisons.

- Fifteen ServerHello cases used both fresh and ticket-bearing clients, with 16 KiB and seven-byte read limits. They cover indices 0, 1 and 65535, framing errors, duplicates, incompatible hashes and the order of checks against version and key share errors.
- Four retry cases at both read limits request P-256 and then select index 0 or 1. The peer inspects both ClientHello messages. A SHA-384 ticket stays in the second offer with AES-256-GCM and disappears with AES-128-GCM.
- Each ticket came from a full authenticated exchange with a local server configured to issue exactly one. A well-formed selection uses a deliberately invalid public key to verify that the client reaches key agreement. The separate loopback controls verify successful authenticated handshakes and application data.

A fresh or withdrawn ticket selection produces unsupported_extension. With a ticket, missing and unoffered shares take precedence over the ticket's hash and index. Incompatible hashes take precedence over invalid indices. The native parser test also checks that changing from AES-128-GCM to ChaCha20-Poly1305 preserves SHA-256 compatibility.

## Performance

Windows x64, Rustls 0.23.49 with AWS-LC and the first-party client. The release build used optimization level 3, fat LTO and one codegen unit. Each run used 96 alternating pairs. The table shows median client-thread cycles per operation and the median paired percentage change. The repeat used the same executable with a new P-256 certificate during the allocator build.

The five selection workloads measure one complete attempt per sample, from opening a connection through rejecting the reply. Each attempt has its own prepared client. Configuration, ticket issuance, diagnostic formatting and client destruction are outside the measurement. The scripted transport reuses its buffers. The loopback server runs on a separate thread for the eight controls.

| Workload | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| Unsolicited selection | 2,132,224 | 306,751 | -85.80% | -85.04% |
| One-byte index | 2,128,821 | 303,678 | -85.77% | -85.77% |
| Duplicate selection | 2,145,064 | 308,727 | -85.69% | -85.56% |
| Invalid index with ticket | 470,608 | 162,320 | -65.72% | -65.86% |
| Incompatible hash with ticket | 470,608 | 160,235 | -65.97% | -65.96% |
| TLS 1.3 full handshake | 4,779,201 | 2,409,699 | -49.31% | -51.78% |
| TLS 1.3 resumed handshake | 2,713,349 | 1,790,132 | -34.96% | -33.95% |
| TLS 1.2 full handshake | 10,685,644 | 2,875,450 | -73.12% | -74.10% |
| TLS 1.2 resumed handshake | 3,393,992 | 1,573,156 | -53.32% | -55.07% |
| TLS 1.2 echo, 64 B | 135,065 | 125,897 | -6.41% | -8.44% |
| TLS 1.2 echo, 16 KiB | 223,314 | 173,117 | -22.61% | -22.60% |
| TLS 1.3 echo, 64 B | 133,453 | 125,355 | -5.68% | -6.89% |
| TLS 1.3 echo, 16 KiB | 213,502 | 175,617 | -17.53% | -18.83% |

## Heap use

Each cell gives Rustls / native. A separate build counted Rust allocations on the client thread. It excludes internal C allocations by AWS-LC. Growth counts only increases in allocation size during reallocation. Live deltas are for the whole batch and include the release of tickets allocated before measurement.

| Workload | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B |
| --- | ---: | ---: | ---: | ---: | ---: |
| Unsolicited selection | 41 / 5 | 20,204 / 6,608 | 7.50 / 0 | 2,792.31 / 0 | 0 / 0 |
| One-byte index | 38 / 5 | 19,184 / 6,608 | 7.41 / 0 | 2,770.19 / 0 | 0 / 0 |
| Duplicate selection | 38 / 5 | 19,184 / 6,608 | 7.50 / 0 | 2,777.31 / 0 | 0 / 0 |
| Invalid index with ticket | 57 / 5 | 21,829 / 6,640 | 13.88 / 0 | 5,553.12 / 0 | -20,064 / 0 |
| Incompatible hash with ticket | 57 / 5 | 21,829 / 6,640 | 14.19 / 0 | 5,581.50 / 0 | -20,064 / 0 |
| TLS 1.3 full handshake | 116 / 5 | 31,234.97 / 8,651 | 8.62 / 0 | 2,829.31 / 0 | 0 / 0 |
| TLS 1.3 resumed handshake | 124 / 5 | 30,611 / 8,689 | 15.06 / 0 | 5,584.25 / 0 | 0 / 0 |
| TLS 1.2 full handshake | 90 / 4 | 26,821.06 / 7,744 | 13.41 / 0 | 3,187.75 / 0 | 0 / 0 |
| TLS 1.2 resumed handshake | 69 / 4 | 22,902 / 7,744 | 8.41 / 0 | 2,781.81 / 0 | 0 / 0 |
| TLS 1.2 echo, 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 echo, 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |
| TLS 1.3 echo, 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 echo, 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |

## Validation and reproduction

The native networking crate passed 185 tests. The default and combined feature builds passed 186 each. The native online and updater libraries passed 753 tests with one live test ignored. Windows 7 x64 and x86 targets passed 96 and 92 focused tests on the development host. Actual Windows 7 execution remains unverified. Compile checks passed for Windows x86 and ARM64, Linux and macOS x64 and ARM64, and FreeBSD x64.

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The native build has no third-party TLS dependencies. These cases do not settle the previously documented differences in [ticket lifetime](2026-12-13-tls-tickets.md) and [repeated retry groups](2026-12-14-tls-retry.md).

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --native-only --require-candidate --selection --pairs 96
```
