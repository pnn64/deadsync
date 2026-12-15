# TLS handshake timing in deadlib-net

Rustls remains the default. The native transport now uses [Connector::open](../../crates/deadlib-net/src/tls/client/connector.rs) for HTTPS, WSS and HTTPS proxies. It validates the host, records the session lookup time and reserves a resumption offer immediately. The first read, write or flush drives the handshake. The pending host and offer share the boxed allocation with the eventual stream. The explicit Connector::connect method still negotiates immediately for callers that need negotiated parameters.

The [probe](../../tools/tls-reference/checks.rs) failed on the previous native implementation during construction. With the new implementation, opening and dropping a connection makes zero transport calls. An invalid host fails immediately. For each of read, empty read, write, empty write and flush, the first operation writes one ClientHello, flushes once and surfaces the scripted read error. The [ticket test](../../tools/tls-reference/tickets.rs) checks that a second connection cannot take an unused first connection's ticket.

The application flushes before returning an HTTPS stream. WSS and the outer HTTPS proxy connection start negotiation on the first write. The handshake keeps the transport available for TCP access on failure and retains any bytes received alongside the server's final handshake message on success.

## Interrupted ServerHello

The reference and native clients see a scripted WouldBlock followed by TimedOut. The test pauses before the first byte, after three bytes of the record header, and after twelve bytes of the response. A flush that read some bytes before WouldBlock succeeds. A flush without progress reports WouldBlock. The next write reports the timeout and the subsequent exchange completes with exactly one ClientHello. The native test also splits a fatal alert across calls.

Only a paused connection allocates a box for the initial key exchange, ClientHello, partially read record and message. Repeated polls reuse the box. The normal blocking path keeps that state on the stack. The paused benchmark uses the twelve-byte case, with two interruptions and a one-byte round trip. It measures the cost of processing the errors without sleeping.

The release comparison passed with local P-256, P-384, P-521, Ed25519 and RSA certificates under TLS 1.2 and 1.3. It exercised the HTTP and WebSocket clients, TLS inside an HTTPS proxy, resumption, rejection and error handling. The native-only application dependency tree excludes Rustls and AWS-LC. The default tree still selects Rustls.

## Windows x64 release results

The reference is Rustls 0.23.49 with AWS-LC. Both builds use optimization level 3, fat LTO and one codegen unit. Each timing is the median client-thread cycles per operation over 48 alternating pairs. Change is the median paired ratio minus one. The loopback server runs on another thread. Full and resumed rows include opening a socket and exchanging a byte. HTTPS polls and WSS messages use established connections.

Heap entries show Rustls / native per operation from a separate instrumented executable linked with the same release libraries. Bytes count initial requests. Growth sums positive reallocation deltas. Rust allocator counters exclude internal C allocations and stack storage.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,088,494 | 2,609,937 | -74.20% | 90 / 4 | 26,818.88 / 7,744 | 13.44 / 0 | 3,187.44 / 0 |
| TLS 1.2 resumed | 3,214,495 | 1,431,634 | -54.82% | 69 / 4 | 22,900 / 7,744 | 8.66 / 0 | 2,807.12 / 0 |
| TLS 1.2 64 B | 131,364 | 121,720 | -6.89% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16 KiB | 222,744 | 176,965 | -19.96% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,622,313 | 2,191,461 | -52.88% | 116 / 4 | 31,232 / 8,570 | 8.53 / 0 | 2,825.44 / 0 |
| TLS 1.3 resumed | 2,669,833 | 1,773,532 | -34.04% | 124 / 4 | 30,608 / 8,608 | 15 / 0 | 5,604.25 / 0 |
| TLS 1.3 64 B | 135,095 | 124,199 | -7.21% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16 KiB | 219,966 | 181,725 | -17.86% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 paused ServerHello | 10,252,735 | 2,747,865 | -73.45% | 90 / 5 | 26,834.88 / 15,752 | 15.66 / 0 | 7,305.19 / 0 |
| TLS 1.3 paused ServerHello | 4,666,515 | 2,254,046 | -52.09% | 116 / 5 | 31,248.09 / 16,578 | 10.47 / 0 | 6,924.94 / 0 |
| TLS 1.2 HTTPS | 157,450 | 148,536 | -6.57% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 136,742 | 125,142 | -8.63% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 158,620 | 146,053 | -7.19% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 134,756 | 124,247 | -8.33% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |

All 14 native workloads used fewer median paired cycles. The two pauses added one 8,008-byte allocation per connection compared with an uninterrupted native handshake. Neither case needed a reallocation. The separate eight-connection cache fill also measured four native allocations per operation and zero growth for each protocol.

## Limits

The native client now [obtains initial randomness at connection creation](2026-12-14-tls-open-entropy.md). The [follow-up comparison](2026-12-14-tls-client-hello-writes.md) adds interrupted ClientHello writes and the second exchange after HelloRetryRequest. The [protected handshake checks](2026-12-14-tls-protected-io.md) extend coverage through TLS 1.3 Finished. A partial read followed by WouldBlock can also affect how Rustls accepts a write before the handshake completes. The partial-progress tests here start with flush. Established read timeouts are covered separately. The public configuration type still differs between native-only and Rustls builds.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
```
