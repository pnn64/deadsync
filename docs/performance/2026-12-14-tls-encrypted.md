# TLS 1.3 EncryptedExtensions

The [native decoder](../../crates/deadlib-net/src/tls/hello/server.rs) and [handshake](../../crates/deadlib-net/src/tls/client/handshake.rs) now use the last ClientHello to check EncryptedExtensions. The client keeps four flags for server name, ticket, pre-shared key and retry cookie. It can reuse the handshake buffers without retaining references to either ClientHello.

The decoder shares field parsing and duplicate checks with ServerHello. It checks framing first, then whether the extension was offered, then whether it belongs in the encrypted message, and finally the selected application protocol. For example, a server that sends a TLS 1.2 ticket acknowledgement here gets a different diagnostic depending on the resumption setting. Both outcomes send an encrypted unsupported_extension alert.

DeadSync does not offer Encrypted Client Hello (ECH). The decoder checks the structure of unsolicited retry configurations to match the reference error, including the public name and nested length fields. It never uses or saves these configurations.

## Behavior

Before this change 40 of the first 54 cases differed from Rustls. The [comparison fixture](../../tools/tls-reference/encrypted.rs) uses a local Rustls server and replaces the body of EncryptedExtensions before the server encrypts it. The server decrypts the client's alert. Each comparison checks the client error kind, exact diagnostic, authenticated alert description and server handshake kind.

| Cases per read limit | Count | Checks |
| --- | ---: | --- |
| Full handshake | 78 | Framing, empty acknowledgements, ALPN, certificate types, key shares, ECH lists, misplaced, unsolicited and duplicate extensions |
| Disabled SNI with ALPN | 5 | Server name and protocol selection, competing errors |
| Empty cache with tickets enabled | 1 | Ticket acknowledgement |
| Resumed handshake | 4 | PSK selection, ticket acknowledgement, extended master secret and duplicates |
| HelloRetryRequest | 3 | Misplaced key, unknown extension and a change of hash that withdraws the first offer's PSK |

Each of the 91 cases ran with 16 KiB and seven-byte read limits. All 182 comparisons passed with each of RSA, P-256, P-384, P-521 and Ed25519 certificates. These are repeated fixtures of the same cases. The runner also runs the [ServerHello](2026-12-14-tls-negotiation.md) and [ticket selection](2026-12-14-tls-selection.md) checks. Unmodified peers exercise successful handshakes and application data.

## Buffer and parser changes

The client validates and hashes an intact EncryptedExtensions message directly from the authenticated record. The [record reader](../../crates/deadlib-net/src/tls/client/wire.rs) retains any following message for its next read. Fragmented messages still use the existing bounded reassembly buffer. The record test encrypts a sample at every split position, including within the handshake header, and checks that the next message survives.

For empty replies and replies containing only a server name acknowledgement, ALPN or both, the decoder skips the general extension list when the complete layout and lengths match. It still checks that the application protocol was offered. The test compares these layouts with general decoding for every binary protocol name length from 1 through 255. This includes names ending in four zero bytes, which look like a server name acknowledgement.

## End-to-end performance

The Windows x64 release builds used optimization level 3, fat LTO and one codegen unit. Each run compared the native client with Rustls 0.23.49 and AWS-LC across 96 alternating pairs. Cycles are per-operation medians on the client thread. Percentage changes are medians of paired ratios minus one. The repeat used the same executable with a fresh P-256 certificate. All 14 workloads used fewer cycles than Rustls in both halves of each run.

Each rejection sample covers four loopback connections, including key generation, key agreement, record processing and the protected alert. The peer runs on a separate thread and verifies the alert on every attempt. The eight successful controls measure full and resumed connections and application echoes. Other release builds ran concurrently with the measurements.

| Workload | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| Nonempty SNI acknowledgement | 4,130,277 | 1,751,308 | -58.08% | -57.19% |
| Unsolicited extension | 3,977,669 | 1,582,266 | -60.10% | -56.41% |
| Misplaced version | 4,049,034 | 1,674,429 | -58.71% | -56.24% |
| Truncated key share | 4,097,077 | 1,714,871 | -58.36% | -56.30% |
| Empty ECH cipher suite list | 4,124,295 | 1,764,012 | -57.36% | -60.22% |
| Duplicate after 512 high IDs | 4,199,666 | 1,769,938 | -57.99% | -61.46% |
| TLS 1.3 full handshake | 4,802,440 | 2,432,581 | -49.21% | -50.43% |
| TLS 1.3 resumed handshake | 2,902,695 | 1,930,530 | -33.58% | -28.00% |
| TLS 1.2 full handshake | 10,475,253 | 2,770,337 | -73.40% | -73.34% |
| TLS 1.2 resumed handshake | 3,307,453 | 1,516,964 | -54.19% | -52.11% |
| TLS 1.2 echo, 64 B | 137,407 | 126,881 | -7.26% | -7.12% |
| TLS 1.2 echo, 16 KiB | 221,867 | 175,380 | -20.92% | -19.89% |
| TLS 1.3 echo, 64 B | 139,911 | 130,805 | -6.40% | -6.74% |
| TLS 1.3 echo, 16 KiB | 221,407 | 182,188 | -18.31% | -17.67% |

## Heap use

Each cell gives Rustls / native. A separate build counted Rust allocations on the client thread. Internal C allocations by AWS-LC are outside the counters. Growth counts only increases in allocation size during reallocation. Live deltas cover the whole batch. In the first implementation the message with 512 high extension IDs followed by a duplicate caused 2,048 bytes of growth. Borrowing the intact record removed that reallocation. All six final rejection workloads used five native allocations, 7,434 requested bytes and zero reallocation growth.

| Workload | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B |
| --- | ---: | ---: | ---: | ---: | ---: |
| Nonempty SNI acknowledgement | 65 / 5 | 22,774 / 7,434 | 7.38 / 0 | 2,764.62 / 0 | 0 / 0 |
| Unsolicited extension | 68 / 5 | 23,082 / 7,434 | 7.50 / 0 | 2,783.88 / 0 | 0 / 0 |
| Misplaced version | 67 / 5 | 23,042 / 7,434 | 7.72 / 0 | 2,811.62 / 0 | 0 / 0 |
| Truncated key share | 65 / 5 | 22,774 / 7,434 | 7.47 / 0 | 2,766.81 / 0 | 0 / 0 |
| Empty ECH cipher suite list | 66 / 5 | 22,775 / 7,434 | 7.47 / 0 | 2,775.38 / 0 | 0 / 0 |
| Duplicate after 512 high IDs | 149 / 5 | 27,190 / 7,434 | 7.59 / 0 | 2,799.69 / 0 | 0 / 0 |
| TLS 1.3 full handshake | 116 / 5 | 31,232.06 / 8,651 | 8.50 / 0 | 2,819.44 / 0 | 0 / 0 |
| TLS 1.3 resumed handshake | 124 / 5 | 30,608 / 8,689 | 14.81 / 0 | 5,581.25 / 0 | 0 / 0 |
| TLS 1.2 full handshake | 90 / 4 | 26,819.19 / 7,744 | 13.47 / 0 | 3,197.31 / 0 | 0 / 0 |
| TLS 1.2 resumed handshake | 69 / 4 | 22,900 / 7,744 | 8.47 / 0 | 2,784.44 / 0 | 0 / 0 |
| TLS 1.2 echo, 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 echo, 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |
| TLS 1.3 echo, 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 echo, 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |

## Isolated parsing

The [hello benchmark](../../tools/tls-reference/hello.rs) uses previously generated handshake bytes. The Rustls side decodes a handshake message and the native side decodes it and checks the offer. Each sample covers 2,048 parses without transport or key generation. The encrypted message selects http/1.1 through ALPN. Each allocation and growth column gives Rustls / native per operation. The repeat used the same executable with another locally issued RSA certificate.

| Input | Rustls cycles | Native cycles | Change | Repeat change | Allocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 | 440 | 129 | -72.52% | -71.64% | 1 / 0 | 0 / 0 |
| TLS 1.3 hybrid | 709 | 160 | -77.81% | -82.88% | 2 / 0 | 0 / 0 |
| TLS 1.3 X25519 | 596 | 120 | -81.15% | -80.44% | 2 / 0 | 0 / 0 |
| HelloRetryRequest | 408 | 103 | -77.52% | -76.13% | 1 / 0 | 0 / 0 |
| EncryptedExtensions | 468 | 68 | -86.79% | -86.32% | 2 / 0 | 0 / 0 |

The first version of the expanded decoder used 88 cycles to parse the ALPN reply. The optimized decoder used 68 and 74 cycles in two runs. The [previous, narrower decoder](2026-12-14-tls-negotiation.md) recorded 64. The first hybrid ServerHello run measured 160 cycles and the repeat measured 122. These are separate runs and the comparisons against Rustls are paired within each run.

## Validation and reproduction

The native networking crate passed 193 tests. The default and combined feature builds passed 194 each. The native online and updater libraries passed 753 tests with one live test ignored. Windows 7 x64 and x86 targets passed 104 and 100 focused tests on the development host. Actual Windows 7 execution remains unverified. Compile checks passed for Windows x86 and ARM64, Linux and macOS x64 and ARM64, and FreeBSD x64.

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The native build has no third-party TLS dependencies. Existing differences in [ticket lifetime](2026-12-13-tls-tickets.md) and [retry groups](2026-12-14-tls-retry.md) remain.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --native-only --require-candidate --encrypted --pairs 96
py tools/tls-reference/run.py --hello --pairs 96
```
