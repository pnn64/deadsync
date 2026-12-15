# Unexpected ClientHello messages

When a TLS server sends a ClientHello, the [native client](../../crates/deadlib-net/src/tls/client/parse/client_hello.rs) now checks the offered cipher suites, compression methods and extension contents before reporting the [handshake ordering error](2026-12-14-tls-ordering.md). It reads borrowed slices and discards the result. A normal connection never enters this decoder.

| Peer input | Fatal alert |
| --- | --- |
| Well-formed ClientHello | unexpected_message (10) |
| Duplicate extension or valid pre-shared key offer followed by more extension bytes | illegal_parameter (47) |
| Malformed recognized field, invalid list length or trailing data | decode_error (50) |

The order of checks matters. A malformed pre-shared key offer produces a decoding error even if another extension follows it. A duplicate extension with a complete outer length is rejected before decoding the second copy's contents.

## Verification against Rustls

The [comparison suite](../../tools/tls-reference/keyshare13/misplaced.rs) ran with P-256, RSA, P-384, P-521 and Ed25519 certificates. Each run checked 449 inputs before ServerHello and again after a P-256 retry. These 898 checks are independent of the certificate. The initial peer sent one record. After retry it split the header after the message type and limited reads to seven bytes. Each comparison checked the I/O error kind, complete diagnostic, number of client flights and exact alert bytes.

Cases include every prefix of the 23 sample extension bodies, nested lengths, duplicate and unknown extensions, opaque data, and trailing bytes. Six cases also ran after an authenticated handshake in both TLS 1.2 and TLS 1.3. All 4,550 comparisons passed across the five fixtures, including 60 protected exchanges.

A separate [native test](../../crates/deadlib-net/src/tls/client/tests.rs) echoes the client's own resumption offer with a 16 KiB cookie, two ALPN identifiers and three extension order seeds. Each offer produced the expected message ordering error.

## Performance

Windows x64 release builds used optimization level 3, fat LTO and one codegen unit. Each workload used 96 alternating pairs against Rustls 0.23.49 with AWS-LC. Cycles are per-operation medians on the client thread. Changes are medians of paired ratios minus one. The repeat used the same executable with a fresh P-256 certificate. Other builds ran concurrently. Every workload had lower native median cycles in both halves of each run.

The six rejection workloads use an in-memory peer and include generating the client's own ClientHello, processing the peer message and sending the fatal alert. Each timed sample covers four attempts. The eight successful controls measure loopback handshakes and application echoes.

| Workload | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| Complete ClientHello | 2,035,945 | 288,889 | -86.05% | -85.49% |
| Duplicate host name | 2,018,275 | 286,996 | -85.99% | -85.73% |
| Empty ALPN identifier | 2,021,485 | 287,682 | -85.74% | -85.58% |
| Empty key share | 2,019,647 | 287,024 | -85.64% | -85.59% |
| Truncated PSK binder list | 2,025,025 | 288,121 | -85.79% | -85.18% |
| PSK followed by early data | 2,021,430 | 286,969 | -85.67% | -85.33% |
| TLS 1.3 full handshake | 4,524,252 | 2,113,977 | -53.04% | -49.82% |
| TLS 1.3 resumed handshake | 2,567,053 | 1,663,152 | -35.22% | -34.11% |
| TLS 1.2 full handshake | 10,656,478 | 2,864,283 | -73.05% | -73.72% |
| TLS 1.2 resumed handshake | 3,422,718 | 1,630,720 | -52.38% | -53.89% |
| TLS 1.2 echo, 64 B | 133,504 | 124,059 | -7.25% | -7.12% |
| TLS 1.2 echo, 16 KiB | 223,194 | 173,806 | -22.23% | -22.26% |
| TLS 1.3 echo, 64 B | 134,337 | 125,441 | -6.82% | -6.48% |
| TLS 1.3 echo, 16 KiB | 220,831 | 181,352 | -18.07% | -18.22% |

## Heap use

The six rejection cases used five native allocations each. All 14 workloads had zero native reallocation growth.

Each cell gives Rustls / native. A separate build counted Rust allocations on the client thread. Internal C allocations by AWS-LC are outside the counters. Growth counts only increases in allocation size during reallocation. Live deltas cover the whole batch.

| Workload | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B |
| --- | ---: | ---: | ---: | ---: | ---: |
| Complete ClientHello | 66 / 5 | 20,393 / 6,448 | 7.47 / 0 | 2,780.25 / 0 | 0 / 0 |
| Duplicate host name | 44 / 5 | 19,192 / 6,285 | 7.41 / 0 | 2,766.94 / 0 | 0 / 0 |
| Empty ALPN identifier | 39 / 5 | 19,187 / 6,278 | 7.50 / 0 | 2,778.25 / 0 | 0 / 0 |
| Empty key share | 39 / 5 | 19,187 / 6,281 | 7.41 / 0 | 2,770 / 0 | 0 / 0 |
| Truncated PSK binder list | 41 / 5 | 19,316 / 6,286 | 7.50 / 0 | 2,781.88 / 0 | 0 / 0 |
| PSK followed by early data | 43 / 5 | 19,413 / 6,292 | 7.53 / 0 | 2,783.50 / 0 | 0 / 0 |
| TLS 1.3 full handshake | 116 / 4 | 31,232.12 / 8,570 | 8.44 / 0 | 2,809.19 / 0 | 0 / 0 |
| TLS 1.3 resumed handshake | 124 / 4 | 30,608 / 8,608 | 15 / 0 | 5,592.12 / 0 | 0 / 0 |
| TLS 1.2 full handshake | 90 / 4 | 26,819.12 / 7,744 | 13.50 / 0 | 3,197.81 / 0 | 0 / 0 |
| TLS 1.2 resumed handshake | 69 / 4 | 22,900 / 7,744 | 8.50 / 0 | 2,786.25 / 0 | 0 / 0 |
| TLS 1.2 echo, 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 echo, 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |
| TLS 1.3 echo, 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 echo, 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |

## Validation and reproduction

The native networking crate passed 203 tests. The default and combined feature builds passed 204 each. The native online and updater libraries passed 753 tests with one live test ignored. Windows 7 x64 and x86 targets passed 114 and 110 focused tests on the development host. Actual Windows 7 execution remains unverified. Compile checks passed for Windows x86 and ARM64, Linux and macOS x64 and ARM64, and FreeBSD x64.

Additional P-256 and RSA runs covered the shared parser and alert paths, including ServerHello negotiation, retries, encrypted extensions, key shares, client certificate requests, ChangeCipherSpec, resumption and [post-handshake messages](2026-12-14-tls-post.md). These checks cover the listed inputs and do not establish complete parity.

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The native build has no third-party TLS dependencies. Existing differences in [ticket lifetime](2026-12-13-tls-tickets.md) and [retry groups](2026-12-14-tls-retry.md) remain.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --native-only --require-candidate --misplaced --pairs 96
```
