# Local CA import and TLS shutdown

## Configuration

The native [connector builder](../../crates/deadlib-net/src/tls/client/connector.rs) and the [Rustls builder](../../tools/tls-reference/tls_config.rs) accept the same inputs in the [local CA comparison](../../tools/tls-reference/configuration/roots.rs). Before this change, the builders returned different messages in 54 of 64 observations. All 64 now match on acceptance, I/O error kind and display text. Each of 32 inputs is tried once as an additional root and once as a replacement set.

The [error mapping](../../crates/deadlib-net/src/tls/client/alert.rs) uses static strings. It reports bad encoding for truncated DER, PEM supplied as DER, trailing data and unsupported explicit versions. It preserves separate diagnostics for mismatched signature algorithms and duplicate extensions. A local error never schedules a TLS alert. The change leaves peer verification and the set of accepted certificates untouched.

The tests include a real CA, short prefixes of its encoding, and small synthetic trust anchors with and without explicit versions. Debug compares against Rustls 0.23.49 directly. Release compares the two public builders. The underlying concrete Rust error types differ.

## Shutdown with pending output

The [shutdown comparison](../../tools/tls-reference/failed/closing.rs) exercises five endings. The peer sends a close notification alone, sends a final message and notification together or in separate reads, or ends the transport with or without a final message. The test transport controls the read boundaries, simulates EOF and records writes without relying on TCP reset timing.

For each ending, the first write blocks or returns zero. The next operation is a read, empty read, write, empty write or flush. The transport then blocks, returns zero, fails with a broken pipe, accepts one byte per call or accepts a full buffer. Each sequence compares 14 operations including recovery. The checks cover returned bytes, errors and counts of transport reads, writes, bytes sent and flushes.

All 3,500 observations per protocol matched for TLS 1.2 and TLS 1.3 without a change to the client stream. Both the root import and shutdown tests passed with a P-256 peer in native-only debug and with P-256 and RSA peers in dual-feature release.

## Windows x64 release results

The native client used fewer cycles in 82 of 84 workloads and tied in 2. Both ties were empty reads with buffered plaintext. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

Rejection used 12.5% to 82.2% fewer client-thread cycles. Adding an invalid CA took two allocations totaling 56 bytes. Replacing the store with one invalid CA took three totaling 96 bytes. Neither implementation grew any allocation in these eight cases. Reserving the iterator's lower bound exactly for replacement roots also brought the valid private-root configuration down from 458 bytes in the [previous native measurement](2026-12-14-tls-shared-config.md) to 338 bytes in this run.

The eight rejection workloads time importing one invalid CA and dropping the returned error. Formatting the error is outside the measurement. The private-root workload sets two ALPN protocols and disables SNI. The extended-root workload adds a valid CA to the shipped set. The four handshake workloads use the private-root settings. The remaining workloads repeat the HTTPS, WSS and stream operations from the [queued write comparison](2026-12-14-tls-queued-flight.md).

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Replace root, truncated DER | 539 | 464 | -12.48% | 3 / 3 | 176 / 96 | 0 / 0 | 0 / 0 |
| Add root, truncated DER | 1,673 | 317 | -80.74% | 3 / 2 | 8,240 / 56 | 0 / 0 | 0 / 0 |
| Replace root, unsupported version | 729 | 480 | -33.73% | 3 / 3 | 176 / 96 | 0 / 0 | 0 / 0 |
| Add root, unsupported version | 1,941 | 332 | -82.19% | 3 / 2 | 8,240 / 56 | 0 / 0 | 0 / 0 |
| Replace root, algorithm mismatch | 1,815 | 503 | -72.31% | 4 / 3 | 248 / 96 | 0 / 0 | 0 / 0 |
| Add root, algorithm mismatch | 1,987 | 347 | -82.02% | 4 / 2 | 8,312 / 56 | 0 / 0 | 0 / 0 |
| Replace root, duplicate extension | 2,222 | 618 | -71.46% | 4 / 3 | 248 / 96 | 0 / 0 | 0 / 0 |
| Add root, duplicate extension | 2,350 | 478 | -79.25% | 4 / 2 | 8,312 / 56 | 0 / 0 | 0 / 0 |
| Private roots | 5,570 | 1,293 | -75.95% | 18 / 6 | 15,954 / 338 | 0 / 0 | 0 / 0 |
| Extended roots | 4,946 | 933 | -81.14% | 15 / 4 | 23,956 / 410 | 0 / 0 | 0 / 0 |
| TLS 1.2 full handshake, private CA and ALPN | 11,366,918 | 3,284,626 | -71.23% | 100 / 4 | 27,028.06 / 7,808 | 13.47 / 0 | 3,197.06 / 0 |
| TLS 1.2 resumed handshake, private CA and ALPN | 3,688,286 | 1,852,552 | -52.04% | 79 / 4 | 23,109 / 7,808 | 8.66 / 0 | 2,810.56 / 0 |
| TLS 1.3 full handshake, private CA and ALPN | 4,692,087 | 2,229,489 | -52.75% | 126 / 4 | 31,442.66 / 8,634 | 8.47 / 0 | 2,811.56 / 0 |
| TLS 1.3 resumed handshake, private CA and ALPN | 2,702,292 | 1,813,948 | -33.02% | 134 / 4 | 30,819 / 8,672 | 14.94 / 0 | 5,609.75 / 0 |
| TLS 1.2 HTTPS | 155,361 | 145,460 | -6.81% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 136,608 | 126,089 | -7.76% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 157,340 | 147,998 | -5.55% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 138,429 | 128,360 | -7.57% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full | 10,630,166 | 2,799,311 | -73.54% | 90 / 4 | 26,822.88 / 7,792 | 13.59 / 0 | 3,206.5 / 0 |
| TLS 1.2 resumed | 3,420,551 | 1,599,551 | -53.36% | 69 / 4 | 22,904 / 7,792 | 8.59 / 0 | 2,807.06 / 0 |
| TLS 1.2 64 B | 136,862 | 126,480 | -8.06% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 226,047 | 194,731 | -14.00% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 140,024 | 128,260 | -7.56% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 270,307 | 251,022 | -6.99% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 101.87 | 34.19 | -66.37% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 108.54 | 44.53 | -58.61% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 33.39 | 14.58 | -55.67% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 150,296 | 133,463 | -10.57% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 52.73 | 36.55 | -29.92% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 1,243 | 1,143 | -7.76% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 318,961 | 289,407 | -9.63% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 318,145 | 308,747 | -3.68% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 328,276 | 293,979 | -9.65% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 209,976 | 191,473 | -9.29% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 211,303 | 200,887 | -4.78% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 207,150 | 188,948 | -9.27% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read after failure | 415.42 | 208.17 | -49.95% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after failure | 314.89 | 169.88 | -46.06% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after failure | 319.36 | 171.94 | -46.46% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 180,168 | 160,863 | -10.06% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 183,872 | 163,250 | -11.48% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 210,230 | 171,546 | -19.10% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 194,786 | 165,976 | -14.33% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response | 261,877 | 227,254 | -13.17% | 3 / 0 | 32,799 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 pair response | 173,398 | 149,562 | -13.74% | 3 / 0 | 6,031 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 mixed response | 238,795 | 204,481 | -13.80% | 5 / 0 | 24,608 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16385 B | 235,098 | 197,008 | -15.66% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 452,650 | 398,499 | -11.61% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 497,428 | 432,713 | -13.79% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 5,138,632 | 2,805,100 | -45.31% | 116 / 4 | 31,237.91 / 8,618 | 8.5 / 0 | 2,822.94 / 0 |
| TLS 1.3 resumed | 2,975,816 | 2,142,457 | -28.37% | 124 / 4 | 30,614 / 8,656 | 15.06 / 0 | 5,608.62 / 0 |
| TLS 1.3 64 B | 135,421 | 125,773 | -7.14% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 224,854 | 194,837 | -13.45% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 142,109 | 127,619 | -9.44% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 296,167 | 283,399 | -4.37% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 102.68 | 34.19 | -66.68% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 107.45 | 44.53 | -58.16% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.13 | 4.13 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 32.47 | 14.07 | -55.55% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 148,581 | 134,348 | -9.64% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 52.73 | 36.55 | -30.69% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 625 | 532 | -14.78% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 332,673 | 303,342 | -9.38% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 328,159 | 315,946 | -3.59% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 327,336 | 291,578 | -10.58% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 208,515 | 189,909 | -8.72% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 215,035 | 200,606 | -6.00% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 217,168 | 197,228 | -8.03% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read after failure | 415.74 | 207.42 | -50.18% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after failure | 321.85 | 168.56 | -47.25% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after failure | 320.73 | 171.06 | -46.65% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 188,801 | 171,172 | -9.23% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 192,124 | 167,794 | -12.68% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 226,850 | 179,400 | -21.56% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 185,261 | 163,977 | -11.41% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 258,290 | 218,423 | -15.85% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 full response | 251,935 | 224,154 | -11.79% | 3 / 0 | 32,792 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 pair response | 172,294 | 153,345 | -10.89% | 3 / 0 | 6,024 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 mixed response | 245,528 | 212,517 | -13.97% | 5 / 0 | 24,601 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16385 B | 231,051 | 198,812 | -14.82% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 442,872 | 397,230 | -10.62% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 484,677 | 422,644 | -12.82% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 571,369 | 492,544 | -13.45% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |

## Scope

All 253 native-only networking tests, 254 default and 254 dual-feature tests passed on Windows x64. The Windows 7 x64 target passed 247 unit tests on the development host. Cargo checked native DeadSync on Windows x64 and the native library on Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64.

Rustls remains the production default. The native builder does not provide Rustls-specific providers, custom verifiers or client identities. These results cover the cases and workloads above.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --configuration --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
```
