# TLS handshake message ordering

The [native decoder](../../crates/deadlib-net/src/tls/client/parse.rs) now checks the message type at each step of the initial handshake. Before reporting an unexpected message, it checks that the message itself is well formed. For example, a Certificate message missing its list length produces a decode_error. A complete but misplaced Finished produces an unexpected_message alert. The reader never treats an unsolicited message as a successful handshake step.

An optional step changes the diagnostic. Before a retry the peer can reply with ServerHello or HelloRetryRequest. After a retry the client expects ServerHello. In TLS 1.3 the client can receive Certificate or CertificateRequest after EncryptedExtensions. After a request it expects Certificate. TLS 1.2 similarly distinguishes a pending CertificateStatus from a previously received one.

The [TLS 1.2](../../crates/deadlib-net/src/tls/client/tls12.rs) and [TLS 1.3](../../crates/deadlib-net/src/tls/client/handshake.rs) clients send alerts using the current write keys. Checking the type before examining the Finished value also distinguishes an unexpected message from a failed verification. Correctly ordered messages keep their existing buffers.

## Behavior

The [comparison suite](../../tools/tls-reference/keyshare13/ordering.rs) ran with P-256, RSA, P-384, P-521 and Ed25519 certificates. All 473 comparisons passed in each run, for 2,365 total. The 140 initial checks do not require a certificate and repeat with each fixture.

| Checks per run | Count | Coverage |
| --- | ---: | --- |
| Before ServerHello | 140 | 35 messages before and after a P-256 retry. Each runs in a single record and split after the type byte with seven-byte reads. |
| Ordinary full handshake | 261 | Four message positions per protocol, including both server Finished messages |
| With client certificate request | 66 | TLS 1.2 ServerHelloDone and TLS 1.3 Certificate, including a second request |
| With stapled status | 2 | TLS 1.2 CertificateStatus and subsequent ServerKeyExchange |
| Resumption | 4 | Well-formed and malformed replacements for Finished in both protocols, followed by a reconnect |

The scripted initial checks compare the error kind, complete diagnostic, number of flights and exact alert bytes. After negotiation, a local Rustls server substitutes one complete handshake message, before encryption where applicable. It authenticates encrypted responses with its own record reader. The resumed cases confirm that TLS 1.2 retains the prior session and TLS 1.3 starts a full handshake after consuming the only ticket.

## Performance

Windows x64 release builds used optimization level 3, fat LTO and one codegen unit. Each workload used 96 alternating pairs against Rustls 0.23.49 with AWS-LC. Cycles are per-operation medians on the client thread. Changes are medians of paired ratios minus one. The repeat used the same executable with a fresh P-256 certificate. All 14 workloads used fewer cycles than Rustls in both halves of each run. Other builds ran concurrently.

The initial and retry benchmarks use an in-memory peer and include ClientHello generation. The four later rejection cases use AES-128-GCM and loopback sockets. Each rejection sample covers four attempts. The loopback server checks the returned alert on a separate thread. The eight successful controls measure handshakes and application echoes.

| Workload | Rustls cycles | Native cycles | Change | Repeat change |
| --- | ---: | ---: | ---: | ---: |
| Finished before ServerHello | 1,892,392 | 256,404 | -86.64% | -85.93% |
| Finished after retry | 2,031,034 | 329,524 | -84.51% | -84.25% |
| TLS 1.2 Finished instead of ServerHelloDone | 3,223,220 | 1,476,055 | -54.28% | -57.04% |
| TLS 1.2 ServerHelloDone instead of Finished | 10,262,448 | 2,790,092 | -73.13% | -73.79% |
| TLS 1.3 Finished instead of Certificate | 4,189,514 | 1,796,525 | -56.81% | -56.12% |
| TLS 1.3 malformed Certificate instead of CertificateVerify | 4,305,684 | 2,067,114 | -51.98% | -50.62% |
| TLS 1.3 full handshake | 4,795,910 | 2,391,974 | -50.36% | -51.18% |
| TLS 1.3 resumed handshake | 2,749,100 | 1,823,826 | -33.24% | -33.15% |
| TLS 1.2 full handshake | 10,056,530 | 2,718,068 | -73.14% | -71.97% |
| TLS 1.2 resumed handshake | 3,301,334 | 1,514,907 | -53.76% | -53.05% |
| TLS 1.2 echo, 64 B | 133,957 | 125,204 | -7.17% | -6.69% |
| TLS 1.2 echo, 16 KiB | 216,461 | 169,512 | -21.15% | -21.81% |
| TLS 1.3 echo, 64 B | 135,171 | 125,619 | -7.39% | -6.69% |
| TLS 1.3 echo, 16 KiB | 215,439 | 177,586 | -18.54% | -18.27% |

## Heap use

The six rejection cases used five native allocations each, except for the retry case which used seven. All 14 workloads had zero native reallocation growth.

Each cell gives Rustls / native. A separate build counted Rust allocations on the client thread. Internal C allocations by AWS-LC are outside the counters. Growth counts only increases in allocation size during reallocation. Live deltas cover the whole batch.

| Workload | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B |
| --- | ---: | ---: | ---: | ---: | ---: |
| Finished before ServerHello | 39 / 5 | 19,171 / 6,240 | 7.59 / 0 | 2,790.62 / 0 | 0 / 0 |
| Finished after retry | 63 / 7 | 21,918 / 8,672 | 16.56 / 0 | 3,518 / 0 | 0 / 0 |
| TLS 1.2 Finished instead of ServerHelloDone | 55 / 5 | 23,782 / 6,608 | 8.44 / 0 | 2,859.06 / 0 | 0 / 0 |
| TLS 1.2 ServerHelloDone instead of Finished | 83 / 5 | 25,980.62 / 6,608 | 13.41 / 0 | 3,188.44 / 0 | 0 / 0 |
| TLS 1.3 Finished instead of Certificate | 70 / 5 | 23,434 / 7,434 | 7.56 / 0 | 2,792.31 / 0 | 0 / 0 |
| TLS 1.3 malformed Certificate instead of CertificateVerify | 73 / 5 | 25,453 / 7,434 | 7.59 / 0 | 2,801.81 / 0 | 0 / 0 |
| TLS 1.3 full handshake | 116 / 4 | 31,235.16 / 8,570 | 8.59 / 0 | 2,831 / 0 | 0 / 0 |
| TLS 1.3 resumed handshake | 124 / 4 | 30,611 / 8,608 | 14.88 / 0 | 5,575.88 / 0 | 0 / 0 |
| TLS 1.2 full handshake | 90 / 4 | 26,820.88 / 7,744 | 13.47 / 0 | 3,190.12 / 0 | 0 / 0 |
| TLS 1.2 resumed handshake | 69 / 4 | 22,902 / 7,744 | 8.62 / 0 | 2,807.31 / 0 | 0 / 0 |
| TLS 1.2 echo, 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 echo, 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |
| TLS 1.3 echo, 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 echo, 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 |

## Validation and reproduction

The native networking crate passed 201 tests. The default and combined feature builds passed 202 each. The native online and updater libraries passed 753 tests with one live test ignored. Windows 7 x64 and x86 targets passed 112 and 108 focused tests on the development host. Actual Windows 7 execution remains unverified. Compile checks passed for Windows x86 and ARM64, Linux and macOS x64 and ARM64, and FreeBSD x64.

Additional P-256 and RSA runs covered the shared parser and alert paths, including ServerHello negotiation, retries, encrypted extensions, key shares, client certificate requests, ChangeCipherSpec, resumption and [post-handshake messages](2026-12-14-tls-post.md). The comparisons cover the listed inputs. A [follow-up comparison](2026-12-14-tls-misplaced.md) covers the contents of misplaced ClientHello extensions.

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The native build has no third-party TLS dependencies. Existing differences in [ticket lifetime](2026-12-13-tls-tickets.md) and [retry groups](2026-12-14-tls-retry.md) remain.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --native-only --require-candidate --ordering --pairs 96
```
