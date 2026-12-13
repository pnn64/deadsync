# TLS compatibility and performance controls

The starting application revision is `516e1beb5`. DeadSync still uses Rustls 0.23.49 and AWS-LC. Both columns below use that implementation with independent client configurations. The comparisons measure natural variation and provide a baseline for a future client. No replacement has passed.

## Run

From the repository root, with the locked crates cached, Python 3 and the OpenSSL 3 command-line tool available, run

```powershell
py tools/tls-reference/run.py
py tools/tls-reference/run.py --pairs 64
```

Use `python3` on Linux. On Windows the runner also checks the Git for Windows installation for OpenSSL. Only the test fixture generator invokes that executable. The tool uses a separate Cargo workspace, release builds and offline mode. It uses the current application HTTP/WebSocket implementation, its pinned roots, and the same Rustls features. Rustls is pinned in the reference manifest to keep comparisons stable.

The first command checks behavior. The second runs those checks before measuring cycles and heap use in separate binaries. Results go to `target/tls-check/{cycles.csv,allocations.csv,summary.md}`. Set `TLS_REFERENCE_TARGET` to select another output directory. Windows uses `QueryThreadCycleTime`. Linux x64 needs permission for per-thread hardware cycles via `perf_event_open`. Other hosts can run the behavior checks.

## Coverage

Windows x64 and Linux x64 passed the controls with both RSA-2048 and ECDSA P-256 leaf certificates, each with TLS 1.2 and TLS 1.3. The server uses one protocol per run and the client retains the application's default protocol list. The CA and leaf keys are ephemeral. The runner removes inherited proxy settings for the child processes and never installs a test CA on the host.

- Both client adapters must negotiate the same protocol and cipher suite. The peer checks full and resumed handshake kinds, DNS SNI, absent IP SNI and the default absence of ALPN.
- A 32,769-byte transfer crosses record boundaries. Fragmented replies must reconstruct the original bytes. Clean shutdown must reach EOF. Truncation must preserve received bytes and produce the same error.
- Unknown issuer and wrong hostname must be rejected before the server receives application data. The error kind and message are compared on the same host.
- A nonblocking read must return `WouldBlock`. A later blocking read times out, then successfully receives the next byte. The timeout was `TimedOut` on Windows and `WouldBlock` on Linux.
- Each adapter carries an HTTPS CONNECT tunnel with an inner TLS stream and a secure WebSocket upgrade with an immediate text frame and a close handshake.
- The production `HttpAgent` also reuses a single TLS connection for two requests and performs a real nested HTTPS proxy request in a subprocess. The production WSS entry point rejects the temporary CA under the default trust policy.

## Comparing a candidate

Implement `Client` in [client.rs](../../tools/tls-reference/client.rs) and change only the `Candidate` alias. The client owns its cache, can use the default roots with or without the additional test CA, and can open a stream over a generic bidirectional transport. Run `py tools/tls-reference/run.py --require-candidate --pairs 64`. The guard was tested to exit with status 2 when the alias still resolves to `Reference`. The guard checks type identity only. A different type still needs independent implementation review.

Compare the paired measurements and allocation profiles, repeat noisy cases, and investigate slower cases before switching. A passing run covers these fixtures only. A production change would also need the [pinned trust checks](2026-12-13-native-tls-roots.md) against the candidate, application API and diagnostic compatibility, network interoperability and supported-platform testing, including Windows 7. The production integration checks currently exercise the existing application backend.

## Windows x64 baseline

Rust 1.100.0 on a Xeon E5-2696 v4, opt-level 3, fat LTO, one codegen unit, panic abort. The performance run used the ECDSA leaf, loopback TCP with Nagle disabled and 64 alternating pairs per workload. Client configurations were built before measurement. The peer ran on a separate thread. Cycles count scheduled client-thread work. Wall time includes waits for the peer. Neither column is a live service latency estimate.

Full and resumed batches each include four connection setups, negotiations, one-byte echo exchanges and client stream drops. The peer checks the handshake kind for every connection. The 64-byte and 16,384-byte cases use 32 round trips per batch on established connections and check every response. Times and cycles are medians per operation. Paired change is the median within-pair cycle ratio minus one.

| Workload | Reference cycles | Second cycles | Paired change | Reference us | Second us |
| --- | ---: | ---: | ---: | ---: | ---: |
| tls12_full | 10,206,283 | 10,099,744 | -0.86% | 7,810.70 | 7,789.77 |
| tls12_resumed | 3,284,488 | 3,310,280 | +0.25% | 1,619.53 | 1,643.12 |
| tls12_64 | 133,086 | 134,468 | +0.65% | 92.16 | 92.28 |
| tls12_16384 | 227,412 | 226,747 | -0.76% | 165.22 | 164.91 |
| tls13_full | 4,672,798 | 4,565,490 | -1.61% | 2,817.91 | 2,813.65 |
| tls13_resumed | 2,639,405 | 2,622,970 | +0.03% | 1,812.15 | 1,792.72 |
| tls13_64 | 123,102 | 121,047 | -1.51% | 88.17 | 86.36 |
| tls13_16384 | 217,254 | 214,259 | -0.72% | 157.16 | 155.58 |

A separate run used thread-local Rust allocator counters. `old` is the reference and `new` is the second Rustls instance. Counts, requested bytes, positive reallocation growth and reallocation calls are averages per operation. Live delta and peak refer to the whole batch. These counters exclude native AWS-LC allocations and the server thread. The eight extra resumed handshakes after priming show ticket cache growth separately. Both TLS 1.3 clients retained 3,762 bytes during this stage. All steady-state measurements ended at zero net growth.

| Workload | Side | N | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B | Peak B |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| tls12_full | old | 32 | 90.00 | 26,820.44 | 13.50 | 3,198.88 | 0 | 12,443 |
| tls12_full | new | 32 | 90.00 | 26,820.88 | 13.53 | 3,213.88 | 0 | 12,443 |
| tls12_resumed_fill | old | 8 | 69.00 | 22,902.00 | 8.75 | 2,818.75 | 0 | 12,495 |
| tls12_resumed_fill | new | 8 | 69.00 | 22,902.00 | 8.62 | 2,795.50 | 0 | 12,495 |
| tls12_resumed | old | 32 | 69.00 | 22,902.00 | 8.50 | 2,784.81 | 0 | 12,495 |
| tls12_resumed | new | 32 | 69.00 | 22,902.00 | 8.56 | 2,801.94 | 0 | 12,495 |
| tls12_64 | old | 32 | 2.00 | 157.00 | 0.00 | 0.00 | 0 | 93 |
| tls12_64 | new | 32 | 2.00 | 157.00 | 0.00 | 0.00 | 0 | 93 |
| tls12_16384 | old | 32 | 2.00 | 32,797.00 | 4.00 | 28,672.00 | 0 | 16,413 |
| tls12_16384 | new | 32 | 2.00 | 32,797.00 | 4.00 | 28,672.00 | 0 | 16,413 |
| tls13_full | old | 32 | 116.00 | 31,234.97 | 8.53 | 2,830.25 | 0 | 13,563 |
| tls13_full | new | 32 | 116.00 | 31,235.06 | 8.53 | 2,825.75 | 0 | 13,563 |
| tls13_resumed_fill | old | 8 | 124.00 | 30,611.00 | 15.00 | 5,614.50 | 3,762 | 17,239 |
| tls13_resumed_fill | new | 8 | 124.00 | 30,611.00 | 15.00 | 5,580.00 | 3,762 | 17,239 |
| tls13_resumed | old | 32 | 124.00 | 30,611.00 | 15.19 | 5,624.62 | 0 | 13,477 |
| tls13_resumed | new | 32 | 124.00 | 30,611.00 | 15.06 | 5,615.62 | 0 | 13,477 |
| tls13_64 | old | 32 | 2.00 | 150.00 | 0.00 | 0.00 | 0 | 86 |
| tls13_64 | new | 32 | 2.00 | 150.00 | 0.00 | 0.00 | 0 | 86 |
| tls13_16384 | old | 32 | 2.00 | 32,790.00 | 4.00 | 28,672.00 | 0 | 16,406 |
| tls13_16384 | new | 32 | 2.00 | 32,790.00 | 4.00 | 28,672.00 | 0 | 16,406 |

The two controls differed by up to 1.61% in paired median cycles. The observed spread describes this run only. The 16 KiB exchange grew buffers by 28,672 bytes per operation in both controls. That is a measurable target to investigate in a future implementation even though the buffers did not remain live.
