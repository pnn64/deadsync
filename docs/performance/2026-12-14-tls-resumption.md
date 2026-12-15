# TLS 1.2 session parameters and ticket renewal

The [native client](../../crates/deadlib-net/src/tls/client/tls12.rs) checks the resumed cipher suite and extended master secret (EMS) setting before hashing the handshake. Rustls 0.23.49 reports the cipher suite first when both change. It sends no alert for either error. DeadSync previously returned a single error for both.

The [ticket decoder](../../crates/deadlib-net/src/tls/client/parse.rs) borrows the ticket identity using the same length checks as the other handshake fields. A TLS 1.2 ticket may be empty. The client checks the lifetime, identity length, available data and trailing bytes before adding the message to the transcript. It waits for a verified Finished before installing a renewal.

## Behavior

Before this change malformed tickets produced a generic error and no alert. Both clients now return the same diagnostic for each tested field and send a fatal DecodeError. During a full handshake the client has already changed write keys, so the alert is encrypted. During resumption it is still plaintext.

The [comparison](../../tools/tls-reference/keyshare13/resumption.rs) runs 424 cases per certificate with P-256, RSA, P-384, P-521 and Ed25519 peers, for 2,120 comparisons. Each case runs with both 16,384-byte and seven-byte read limits, included in the counts.

| Cases per certificate | Count | Checks |
| --- | ---: | --- |
| Changed session parameters | 12 | Suite, EMS and both together, with session IDs and tickets |
| Malformed replacement tickets | 372 | Ten bodies, separate records, coalescing with ServerHello and every internal split point |
| Full and resumed exchanges with the local Rustls server | 40 | Error kind, exact diagnostic, server alert, handshake kind and reconnect |

The scripted peer echoes the fresh session ID and checks exact response bytes. Both clients resume with the original server after the scripted rejections. In the full server exchanges, each rejected initial ticket leads to a fresh handshake and each rejected renewal leaves the prior session usable.

## Performance

Windows x64 release builds used optimization level 3, fat LTO and one codegen unit. Each workload used 96 alternating pairs against Rustls 0.23.49 with AWS-LC. Cycles are per-operation medians on the client thread. Changes are medians of paired ratios minus one. The repeat used the same executable with a fresh P-256 certificate. All 14 workloads used fewer cycles than Rustls in both halves of each run. Other builds ran concurrently.

Each rejection sample covers four attempts using a reusable in-memory peer. ClientHello generation, processing the reply and returning the error are timed. Session creation, fixture setup, detailed error comparisons and a final successful resumption are outside the counters. The successful controls and the separate renewal benchmark use loopback sockets with a Rustls server on a separate thread.

| Workload | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| Changed cipher suite | 2,001,977 | 278,902 | -86.46% | -85.90% |
| Changed EMS | 2,043,737 | 273,470 | -86.57% | -86.13% |
| Short lifetime field | 2,075,921 | 311,635 | -85.43% | -85.13% |
| Short length field | 2,051,474 | 303,980 | -85.32% | -85.10% |
| Truncated ticket | 2,061,791 | 306,120 | -85.31% | -85.07% |
| Trailing data | 2,018,001 | 302,087 | -85.34% | -85.41% |
| TLS 1.3 full handshake | 4,999,991 | 2,561,839 | -49.35% | -51.34% |
| TLS 1.3 resumed handshake | 2,869,688 | 1,969,464 | -32.12% | -33.08% |
| TLS 1.2 full handshake | 10,734,456 | 2,845,735 | -73.40% | -73.58% |
| TLS 1.2 resumed handshake | 3,489,830 | 1,652,698 | -52.89% | -54.53% |
| TLS 1.2 echo, 64 B | 134,938 | 126,254 | -6.38% | -7.16% |
| TLS 1.2 echo, 16 KiB | 227,200 | 177,960 | -22.01% | -21.18% |
| TLS 1.3 echo, 64 B | 137,544 | 127,626 | -6.82% | -6.97% |
| TLS 1.3 echo, 16 KiB | 222,192 | 182,597 | -17.84% | -18.78% |

## Successful ticket renewal

| Workload | Rustls cycles | Native cycles | Change |
| --- | ---: | ---: | ---: |
| Renew with AES-128-GCM | 3,521,713 | 1,676,349 | -52.51% |
| Renew with AES-256-GCM | 3,521,055 | 1,717,532 | -51.25% |
| Renew with ChaCha20-Poly1305 | 3,507,171 | 1,708,643 | -51.66% |
| Empty ticket with AES-128-GCM | 3,552,580 | 1,749,250 | -50.22% |

## Heap use

All six rejection cases had zero native reallocation growth and zero net live bytes. Changing the suite or EMS setting took six native allocations. Malformed ticket bodies took five. Each cell gives Rustls / native. A separate build counted Rust allocations on the client thread. Internal C allocations by AWS-LC are outside the counters. Growth counts only increases in allocation size during reallocation. Live deltas cover the whole batch.

| Workload | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B |
| --- | ---: | ---: | ---: | ---: | ---: |
| Changed cipher suite | 41 / 6 | 20,948 / 6,807 | 7.84 / 0 | 2,898.31 / 0 | 0 / 0 |
| Changed EMS | 41 / 6 | 20,948 / 6,799 | 8.19 / 0 | 2,953.88 / 0 | 0 / 0 |
| Short lifetime field | 51 / 5 | 22,133 / 6,768 | 8.38 / 0 | 3,028.44 / 0 | 0 / 0 |
| Short length field | 51 / 5 | 22,133 / 6,768 | 7.69 / 0 | 2,848.44 / 0 | 0 / 0 |
| Truncated ticket | 51 / 5 | 22,133 / 6,768 | 7.97 / 0 | 2,904.69 / 0 | 0 / 0 |
| Trailing data | 53 / 5 | 22,174 / 6,768 | 7.94 / 0 | 2,900.81 / 0 | 0 / 0 |
| TLS 1.3 full handshake | 116 / 5 | 31,232.03 / 8,651 | 8.59 / 0 | 2,836.56 / 0 | 0 / 0 |
| TLS 1.3 resumed handshake | 124 / 5 | 30,608 / 8,689 | 15 / 0 | 5,590.62 / 0 | 0 / 0 |
| TLS 1.2 full handshake | 90 / 4 | 26,819 / 7,744 | 13.50 / 0 | 3,205.88 / 0 | 0 / 0 |
| TLS 1.2 resumed handshake | 69 / 4 | 22,900 / 7,744 | 8.56 / 0 | 2,797.62 / 0 | 0 / 0 |
| TLS 1.2 echo, 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 echo, 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |
| TLS 1.3 echo, 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 echo, 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |
| Renew with AES-128-GCM | 72 / 4 | 24,048 / 7,904 | 9.19 / 0 | 3,004.81 / 0 | 0 / 0 |
| Renew with AES-256-GCM | 72 / 4 | 24,112 / 7,904 | 9.19 / 0 | 2,968.94 / 0 | 0 / 0 |
| Renew with ChaCha20-Poly1305 | 72 / 4 | 24,104 / 7,904 | 9 / 0 | 2,947.69 / 0 | 0 / 0 |
| Empty ticket with AES-128-GCM | 71 / 4 | 23,888 / 7,904 | 9 / 0 | 2,932.44 / 0 | 0 / 0 |

## Validation and reproduction

The native networking crate passed 194 tests. The default and combined feature builds passed 195 each. The native online and updater libraries passed 753 tests with one live test ignored. Windows 7 x64 and x86 targets passed 105 and 101 focused tests on the development host. Actual Windows 7 execution remains unverified. Compile checks passed for Windows x86 and ARM64, Linux and macOS x64 and ARM64, and FreeBSD x64.

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The native build has no third-party TLS dependencies. Existing differences in [ticket lifetime](2026-12-13-tls-tickets.md) and [retry groups](2026-12-14-tls-retry.md) remain.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --native-only --require-candidate --resumption --pairs 96
py tools/tls-reference/run.py --native-only --require-candidate --renewal --pairs 96
```
