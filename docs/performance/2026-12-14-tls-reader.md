# TLS handshake header costs

The [native reader](../../crates/deadlib-net/src/tls/client/wire.rs) previously created an I/O error when it saw an oversized handshake header during lookahead. It then discarded the error and fell back to the normal decoder, which created the same error again. The reader now stores a reason on the stack and creates one I/O error only when it can report the failure. Both handshake limits use static messages.

A peer can send the header and stop in the middle of the containing record. The [client tests](../../crates/deadlib-net/src/tls/client/tests.rs) check that a truncated record yields UnexpectedEof and a paused read yields WouldBlock. Completing the paused record yields InvalidData with the same diagnostic and no alert. These cases use record payloads of 5, 4,092, 16,384 and 18,431 bytes.

## Allocations before and after the change

These measurements compare the [streaming reader](2026-12-14-tls-join.md) before and after deferring error construction. Each cell gives previous / current. Neither version reallocated on these six workloads.

| Input | Allocations/op | Initial B/op | Peak B |
| --- | ---: | ---: | ---: |
| Oversized handshake header | 8 / 4 | 6,386 / 6,185 | 6,265 / 6,185 |
| Header split across two records | 6 / 5 | 6,273 / 6,193 | 6,273 / 6,193 |
| Oversized header after Finished | 6 / 5 | 6,281 / 6,201 | 6,281 / 6,201 |
| 65,535 wire bytes | 5 / 5 | 71,739 / 71,739 | 71,739 / 71,739 |
| 65,536 wire bytes | 6 / 5 | 71,743 / 71,701 | 71,743 / 71,701 |
| 4 KiB fragments | 6 / 5 | 71,731 / 71,689 | 71,731 / 71,689 |

## Isolated reader timings

A local release harness compiled these two readers together. Each operation constructs a reader over the same in-memory records, reads one handshake into a fresh vector, checks success or failure, then drops the buffers. The coalesced input in this test starts with an empty Finished message. The full client benchmark below uses a 12-byte Finished body. Each run used 96 alternating pairs of 128 operations after warmup. Cycle counts are first-run medians per operation. Changes are medians of the paired ratios.

| Input | Previous cycles | Current cycles | Change | Second run | Third run |
| --- | ---: | ---: | ---: | ---: | ---: |
| Oversized header | 1,310 | 715 | -45.35% | -45.06% | -44.65% |
| Split header | 1,098 | 912 | -17.08% | -16.69% | -16.38% |
| Coalesced header | 1,060 | 892 | -15.71% | -15.54% | -15.38% |
| 128-byte body | 562 | 562 | +0.15% | -0.49% | +0.00% |
| 16,000-byte body | 2,847 | 2,848 | +0.45% | -0.04% | -0.77% |
| 65,535 wire bytes | 12,548 | 12,264 | -0.07% | +0.04% | +0.07% |
| 65,536 wire bytes | 11,680 | 11,511 | -0.85% | -1.74% | -1.70% |
| 4 KiB fragments | 11,573 | 11,403 | -4.43% | -6.93% | -1.39% |

## Rechecking the earlier timing increases

The [earlier comparison](2026-12-14-tls-join.md) found six higher cycle counts when switching between separate native executables. To check that result, a second local harness compiled the same two earlier readers together, both **before** the error change described here. Both clients shared the same cryptographic code. The comparison used the P-256 fixture, 96 alternating pairs per run and the full client, including key generation for connections and loopback I/O for successful exchanges.

| Workload | Separate processes | Paired run | Paired repeat |
| --- | ---: | ---: | ---: |
| Oversized handshake header | +2.68% | +0.91% | -0.33% |
| Header split across two records | +1.11% | +0.36% | -1.01% |
| TLS 1.3 full handshake | +1.50% | -0.29% | -0.14% |
| TLS 1.3 resumed handshake | +0.57% | -1.29% | +0.68% |
| TLS 1.2 echo, 16 KiB | +0.75% | -0.37% | +0.74% |
| TLS 1.3 echo, 16 KiB | +1.86% | -0.64% | -0.17% |

Four changes switched direction between the two runs. The other two used fewer cycles in both runs. These results do not show a consistent slowdown in those six workloads. The allocation counters did show extra work on the oversized header.

## Current client against Rustls

The [comparison suite](../../tools/tls-reference/keyshare13/bounds.rs) matched Rustls 0.23.49 with AWS-LC on 2,120 checks across P-256, RSA, P-384, P-521 and Ed25519 fixtures. Each fixture covered 280 initial and retry cases and 144 authenticated cases. The new cases check both complete and truncated records. A separate local comparison matched the preceding native reader on the same 9,240 combinations of record sizing, read limits, message lengths, header splits and suffixes as the [earlier test](2026-12-14-tls-join.md).

The release benchmark used Windows thread cycles and a P-256 fixture. Each run used 96 pairs per workload. The first run supplies the median cycle counts and both runs show the median of paired changes. The rejection measurements include the cost of starting the connection.

| Workload | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| Oversized handshake header | 2,056,331 | 287,627 | -86.34% | -86.29% |
| Header split across two records | 2,004,529 | 281,948 | -86.00% | -86.05% |
| Oversized header after Finished | 2,056,825 | 281,454 | -86.61% | -85.71% |
| 65,535 wire bytes | 2,127,778 | 303,431 | -85.78% | -85.72% |
| 65,536 wire bytes | 2,111,782 | 296,133 | -86.07% | -86.05% |
| 4 KiB fragments | 2,105,416 | 294,706 | -86.17% | -85.66% |
| TLS 1.3 full handshake | 4,720,759 | 2,199,088 | -52.34% | -52.27% |
| TLS 1.3 resumed handshake | 2,630,241 | 1,682,770 | -36.10% | -32.16% |
| TLS 1.2 full handshake | 10,783,102 | 2,877,974 | -73.39% | -74.07% |
| TLS 1.2 resumed handshake | 3,473,038 | 1,641,174 | -53.10% | -54.97% |
| TLS 1.2 echo, 64 B | 135,435 | 125,945 | -6.85% | -5.83% |
| TLS 1.2 echo, 16 KiB | 224,734 | 175,957 | -21.44% | -21.09% |
| TLS 1.3 echo, 64 B | 136,690 | 126,991 | -6.85% | -5.30% |
| TLS 1.3 echo, 16 KiB | 225,200 | 187,515 | -17.02% | -17.15% |

## Heap use

Each cell gives Rustls / native. A separate build counted Rust allocations on the client thread. Internal C allocations by AWS-LC are outside the counters. Growth counts only increases in allocation size during reallocation. Live deltas and peaks cover the whole batch. Bytes/op counts initial allocation sizes separately from growth.

| Workload | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B | Peak B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Oversized handshake header | 35 / 4 | 19,148 / 6,185 | 7.53 / 0 | 2,789.25 / 0 | 0 / 0 | 11,419 / 6,185 |
| Header split across two records | 35 / 5 | 19,148 / 6,193 | 7.41 / 0 | 2,776.56 / 0 | 0 / 0 | 11,419 / 6,193 |
| Oversized header after Finished | 35 / 5 | 19,148 / 6,201 | 7.72 / 0 | 2,796.75 / 0 | 0 / 0 | 11,419 / 6,201 |
| 65,535 wire bytes | 39 / 5 | 19,171 / 71,739 | 11.47 / 0 | 64,219.38 / 0 | 0 / 0 | 72,863 / 71,739 |
| 65,536 wire bytes | 36 / 5 | 19,127 / 71,701 | 11.47 / 0 | 64,215.94 / 0 | 0 / 0 | 72,942 / 71,701 |
| 4 KiB fragments | 36 / 5 | 19,127 / 71,689 | 11.53 / 0 | 64,222.38 / 0 | 0 / 0 | 72,942 / 71,689 |
| TLS 1.3 full handshake | 116 / 4 | 31,231.78 / 8,570 | 8.50 / 0 | 2,833.81 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 resumed handshake | 124 / 4 | 30,608 / 8,608 | 15 / 0 | 5,584.75 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.2 full handshake | 90 / 4 | 26,819.06 / 7,744 | 13.62 / 0 | 3,216.88 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 resumed handshake | 69 / 4 | 22,900 / 7,744 | 8.47 / 0 | 2,782.50 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 echo, 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 echo, 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.3 echo, 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 echo, 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |

## Validation and reproduction

The native networking crate passed 209 tests. The default and combined feature builds passed 210 each. The native online and updater libraries passed 753 tests with one live test ignored. Windows 7 x64 and x86 targets passed 206 and 202 library tests on the development host. Actual Windows 7 execution remains unverified. Compile checks passed for Windows x86 and ARM64, Linux and macOS x64 and ARM64, and FreeBSD x64.

Additional P-256 and RSA runs covered the shared parser and alert paths, including [unexpected ClientHello messages](2026-12-14-tls-misplaced.md), ServerHello negotiation, retries, encrypted extensions, key shares, client certificate requests, ChangeCipherSpec, resumption and [post-handshake messages](2026-12-14-tls-post.md). These checks cover the listed inputs and do not establish complete parity.

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The native build has no third-party TLS dependencies. Existing differences in [ticket lifetime](2026-12-13-tls-tickets.md) and [retry groups](2026-12-14-tls-retry.md) remain.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --native-only --require-candidate --bounds --pairs 96
```
