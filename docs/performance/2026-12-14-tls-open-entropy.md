# Initial TLS randomness at connection creation

The native [connector](../../crates/deadlib-net/src/tls/client/connector.rs) now obtains the randomness for the first ClientHello and its initial key shares before returning the connection. Previously, a caller could successfully open a connection and only discover the entropy failure on the first read, write or flush.

[Preparation](../../crates/deadlib-net/src/tls/client/handshake.rs) follows name validation and session reservation. It includes rejection sampling for the NIST curves. A cold offer retains the X25519, ML-KEM-768 and P-384 seeds. A cached group only needs its own seeds. Their existing secret wrappers clear owned storage on drop. First I/O consumes the seeds to derive the public shares and encode the hello. Opening and dropping a connection performs no transport I/O. A retry requesting a different group or a subsequent TLS 1.2 key exchange still needs fresh randomness when that exchange starts.

## Checks

The [Rustls probe](../../tools/tls-reference/checks.rs) fails each of the three ClientHello draws exposed through SecureRandom and checks that opening fails with io::ErrorKind::Other and the message `failed to get random bytes`. The [native tests](../../crates/deadlib-net/src/tls/client/tests/entropy.rs) suppress each initial draw in turn. Thirteen injected failures cover a cold connection and four group hints. Any attempted socket operation during open fails the test. The tests also check invalid name precedence, consumption of a reserved TLS 1.3 ticket and successful transmission of the initial hello with all further initial draws disabled.

The clients use different internal random sources. Native TLS gets the hello fields in one call and draws the share seeds separately. The tests compare the observable construction failure. They do not simulate an OS entropy outage or failures inside AWS-LC.

The Windows 7 x64 target passed 223 library tests on the Windows build host. Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64 passed cargo check. The release comparison used P-256, P-384, P-521, RSA and Ed25519 certificates.

## Windows x64 release results

The two new rows use a fresh connection with a shared configuration and no cached session. The open-and-drop case ends before I/O. In the send case the client writes its first ClientHello and the transport returns ConnectionReset on read. Rustls derives its initial shares at open. The native client defers that work until first I/O, so the send case includes share derivation for both clients. Neither case requires a server. The remaining workloads repeat the [application I/O comparison](2026-12-14-tls-first-io.md).

The reference is Rustls 0.23.49 with AWS-LC. Both builds use optimization level 3, fat LTO and one codegen unit. Each timing is the median client-thread cycles per operation over 48 alternating pairs. Change is the median paired ratio minus one. The loopback server runs on another thread. Full and resumed rows include opening a socket and exchanging a byte. HTTPS polls and WSS messages use established connections.

Heap entries show Rustls / native per operation from a separate instrumented executable linked with the same release libraries. Bytes count initial requests. Growth sums positive reallocation deltas. Rust allocator counters exclude internal C allocations and stack storage.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 11,071,937 | 3,009,208 | -72.80% | 90 / 4 | 26,821.25 / 7,744 | 13.5 / 0 | 3,202.31 / 0 |
| TLS 1.2 resumed | 3,374,401 | 1,567,559 | -53.61% | 69 / 4 | 22,902 / 7,744 | 8.59 / 0 | 2,813.31 / 0 |
| TLS 1.2 64 B | 133,562 | 123,582 | -7.55% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16 KiB | 219,589 | 173,992 | -20.94% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,599,678 | 2,278,629 | -50.76% | 116 / 4 | 31,234.88 / 8,570 | 8.59 / 0 | 2,834.81 / 0 |
| TLS 1.3 resumed | 2,648,926 | 1,724,475 | -34.37% | 124 / 4 | 30,611 / 8,608 | 15.19 / 0 | 5,611.12 / 0 |
| TLS 1.3 64 B | 139,595 | 127,800 | -8.05% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16 KiB | 229,792 | 188,465 | -18.21% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| Open and drop | 2,048,786 | 3,162 | -99.85% | 32 / 1 | 14,960 / 1,216 | 7.5 / 0 | 2,792.69 / 0 |
| Open and send | 2,041,600 | 292,137 | -85.59% | 33 / 3 | 19,056 / 7,360 | 7.5 / 0 | 2,786.75 / 0 |
| TLS 1.2 full, interrupted reads | 11,070,126 | 2,934,715 | -73.55% | 90 / 5 | 26,853.06 / 10,032 | 20.44 / 0 | 19,571.5 / 0 |
| TLS 1.2 full, interrupted client write | 10,941,499 | 2,944,675 | -73.30% | 90 / 5 | 26,820.81 / 10,000 | 13.59 / 0 | 3,213.19 / 0 |
| TLS 1.2 first write | 10,877,021 | 2,913,835 | -73.26% | 92 / 7 | 26,934.25 / 15,895 | 15.44 / 0 | 7,295.12 / 0 |
| TLS 1.2 first read | 10,851,147 | 2,873,749 | -73.40% | 90 / 5 | 26,837.19 / 15,864 | 15.56 / 0 | 7,296.62 / 0 |
| TLS 1.2 paused ServerHello | 10,858,034 | 2,915,728 | -73.19% | 90 / 5 | 26,837 / 15,864 | 15.34 / 0 | 7,270.56 / 0 |
| TLS 1.2 interrupted send | 10,844,068 | 2,938,913 | -73.03% | 90 / 5 | 26,820.38 / 15,848 | 13.41 / 0 | 3,185.69 / 0 |
| TLS 1.2 renewal, interrupted reads | 3,695,721 | 1,707,600 | -53.77% | 72 / 5 | 24,142 / 10,192 | 18.22 / 0 | 23,481.88 / 0 |
| TLS 1.2 renewal, interrupted Finished | 3,568,576 | 1,727,109 | -51.68% | 72 / 5 | 24,110 / 10,160 | 8.97 / 0 | 2,928.5 / 0 |
| TLS 1.3 first write | 4,869,909 | 2,536,844 | -48.19% | 118 / 7 | 31,347.94 / 16,721 | 10.72 / 0 | 6,936.44 / 0 |
| TLS 1.3 first read | 4,895,097 | 2,537,283 | -48.33% | 116 / 5 | 31,250.88 / 16,690 | 10.47 / 0 | 6,921 / 0 |
| TLS 1.3 paused ServerHello | 4,937,378 | 2,562,800 | -48.25% | 116 / 5 | 31,251 / 16,690 | 10.56 / 0 | 6,921.19 / 0 |
| TLS 1.3 interrupted protected reads | 5,011,212 | 2,627,690 | -48.05% | 116 / 5 | 31,267.06 / 9,834 | 14.53 / 0 | 15,117.56 / 0 |
| TLS 1.3 interrupted Finished | 4,941,631 | 2,607,879 | -47.66% | 116 / 5 | 31,235.06 / 9,802 | 8.38 / 0 | 2,813.19 / 0 |
| TLS 1.3 blocked Finished + read timeout | 4,930,656 | 2,583,049 | -47.64% | 116 / 5 | 31,235.12 / 9,802 | 8.53 / 0 | 2,838.56 / 0 |
| TLS 1.3 interrupted send | 4,982,266 | 2,713,568 | -45.56% | 116 / 5 | 31,234.94 / 16,674 | 8.5 / 0 | 2,827.31 / 0 |
| TLS 1.3 interrupted retry send | 4,999,195 | 2,508,857 | -50.31% | 114 / 7 | 30,376.78 / 18,280 | 17.47 / 0 | 3,535.38 / 0 |
| TLS 1.2 HTTPS | 155,197 | 146,846 | -5.74% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 136,268 | 125,835 | -7.54% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 156,085 | 147,151 | -5.67% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 135,565 | 125,667 | -7.60% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |

## Limits

Rustls remains the production default. Arbitrary combinations of nonblocking reads, writes and flushes remain unverified. The public TLS configuration type still differs between builds.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
```
