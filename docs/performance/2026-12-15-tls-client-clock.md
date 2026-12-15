# Client time for certificate checks and resumption

The [native connector](../../crates/deadlib-net/src/tls/client/connector.rs) and [Rustls builder](../../tools/tls-reference/tls_config.rs) accept `time_provider`, a thread-safe callback returning optional Unix time in whole seconds. A missing value means the time is unavailable. Both use the system clock by default. A caller that supplies a clock must keep it accurate because certificate validity and session expiry depend on it.

The [native client](../../crates/deadlib-net/src/tls/client/mod.rs) skips the clock lookup on a cold open. When a session exists, it selects the session under the cache lock and releases the lock before invoking the callback. Established connections keep the callback for later TLS 1.3 tickets. The native client stores a shared callback when configured. The default continues to use the system clock directly.

## Observable behavior

| When time is unavailable | Result |
| --- | --- |
| [Certificate verification](../../crates/deadlib-net/src/tls/client/parse.rs) | The handshake fails with `InvalidData` and the message `failed to get current time`. |
| Cached session lookup | The client skips the offer and can negotiate a full handshake. A selected TLS 1.3 ticket stays consumed. |
| [TLS 1.2 session storage](../../crates/deadlib-net/src/tls/client/tls12/progress.rs) | The handshake succeeds without saving the new session. |
| [TLS 1.3 ticket receipt](../../crates/deadlib-net/src/tls/client/stream.rs) | Ticket processing returns an error, even with resumption disabled. |

## Comparison coverage

The [clock checks](../../tools/tls-reference/configuration/clock.rs) compare certificate errors with times before and after the validity interval and with no time available. They exercise the direct native connector and the shared builder against Rustls 0.23.49. TLS 1.2 checks compare the number of clock calls and whether each connection resumed. A ticket with a 60-second lifetime is offered at second 60 and expires at second 61.

The [TLS 1.3 tests](../../tools/tls-reference/tickets.rs) now inspect the next ClientHello from both clients. They compare ticket identity, obfuscated age, expiry, single use and unavailable time. The [native unit tests](../../crates/deadlib-net/src/tls/client/tests.rs) also verify that losing the clock for one offer leaves the older ticket available. Only the test clients use controlled time. The peer and operating system clocks stay unchanged.

All 24 certificate and TLS 1.2 comparisons and nine TLS 1.3 comparisons passed in native-only debug with a P-256 peer and in dual-feature release with P-256 and RSA peers.

## Windows x64 release results

The native client used fewer cycles in 93 of 95 workloads and tied in 2. Both ties were empty reads with buffered plaintext. Compared with Rustls, none increased the number of Rust allocations, allocated bytes, reallocations or growth.

The four new handshake workloads used 33.2% to 74.7% fewer client-thread cycles. Each used four Rust allocations and zero growth, compared with 69 to 124 allocations and 2,806 to 5,638 bytes of growth for Rustls.

Compared with the preceding native build, storing the optional clock added 16 bytes to each measured native connector construction and 16 bytes per connection in the repeated handshake workloads, including when using the system clock. Counts, reallocations and growth were unchanged. Established HTTPS, WSS and stream operations allocated the same number of bytes as before.

The four custom clock workloads use the same fixed time and count callback invocations on both clients. Each operation opens a loopback connection, completes a full or resumed handshake and exchanges one byte in each direction. Configuration is outside these timings. Separate workloads cover TLS 1.2 ticket renewal, TLS 1.3 session tickets and the [configuration, application and stream measurements](2026-12-15-tls-root-import.md). Repeated controls are counted once. Windows reported a local socket address conflict (10048) during the first TLS 1.2 renewal timing run. The table excludes that partial run and uses the complete rerun with the same executable.

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Replace root, truncated DER | 541 | 470 | -13.01% | 3 / 3 | 176 / 96 | 0 / 0 | 0 / 0 |
| Add root, truncated DER | 1,720 | 327 | -80.23% | 3 / 2 | 8,240 / 56 | 0 / 0 | 0 / 0 |
| Replace root, unsupported version | 722 | 489 | -32.33% | 3 / 3 | 176 / 96 | 0 / 0 | 0 / 0 |
| Add root, unsupported version | 1,855 | 343 | -81.29% | 3 / 2 | 8,240 / 56 | 0 / 0 | 0 / 0 |
| Replace root, algorithm mismatch | 818 | 508 | -38.02% | 4 / 3 | 248 / 96 | 0 / 0 | 0 / 0 |
| Add root, algorithm mismatch | 1,929 | 367 | -81.00% | 4 / 2 | 8,312 / 56 | 0 / 0 | 0 / 0 |
| Replace root, duplicate extension | 1,139 | 624 | -45.20% | 4 / 3 | 248 / 96 | 0 / 0 | 0 / 0 |
| Add root, duplicate extension | 2,254 | 471 | -79.08% | 4 / 2 | 8,312 / 56 | 0 / 0 | 0 / 0 |
| Private roots | 4,028 | 1,319 | -67.21% | 18 / 6 | 15,954 / 354 | 0 / 0 | 0 / 0 |
| Extended roots | 4,883 | 939 | -80.71% | 15 / 4 | 23,956 / 426 | 0 / 0 | 0 / 0 |
| TLS 1.2 full handshake, private CA and ALPN | 10,722,328 | 2,681,303 | -74.85% | 100 / 4 | 27,026.5 / 7,824 | 13.47 / 0 | 3,200.38 / 0 |
| TLS 1.2 full handshake, custom clock | 10,730,203 | 2,729,564 | -74.67% | 90 / 4 | 26,821 / 7,808 | 13.44 / 0 | 3,192 / 0 |
| TLS 1.2 resumed handshake, private CA and ALPN | 3,369,627 | 1,483,134 | -55.69% | 79 / 4 | 23,107 / 7,824 | 8.47 / 0 | 2,775.75 / 0 |
| TLS 1.2 resumed handshake, custom clock | 3,349,844 | 1,494,274 | -55.95% | 69 / 4 | 22,902 / 7,808 | 8.66 / 0 | 2,805.69 / 0 |
| TLS 1.3 full handshake, private CA and ALPN | 4,829,796 | 2,288,617 | -52.67% | 126 / 4 | 31,440.19 / 8,650 | 8.59 / 0 | 2,844.88 / 0 |
| TLS 1.3 full handshake, custom clock | 4,882,448 | 2,307,630 | -52.50% | 116 / 4 | 31,235.09 / 8,634 | 8.47 / 0 | 2,819.88 / 0 |
| TLS 1.3 resumed handshake, private CA and ALPN | 2,725,010 | 1,795,071 | -33.77% | 134 / 4 | 30,816 / 8,688 | 15.12 / 0 | 5,617.88 / 0 |
| TLS 1.3 resumed handshake, custom clock | 2,706,929 | 1,817,350 | -33.21% | 124 / 4 | 30,611 / 8,672 | 15.19 / 0 | 5,638 / 0 |
| TLS 1.2 HTTPS | 163,164 | 150,207 | -7.46% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 136,145 | 125,941 | -7.31% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 160,966 | 151,174 | -6.62% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 147,933 | 130,387 | -9.88% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full | 11,455,458 | 3,256,859 | -71.75% | 90 / 4 | 26,821.31 / 7,808 | 13.59 / 0 | 3,206.81 / 0 |
| TLS 1.2 resumed | 3,833,540 | 1,966,309 | -49.61% | 69 / 4 | 22,902 / 7,808 | 8.53 / 0 | 2,795.44 / 0 |
| TLS 1.2 64 B | 139,904 | 126,110 | -9.74% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 224,929 | 194,141 | -13.83% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 132,118 | 121,812 | -8.32% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 261,411 | 245,291 | -6.36% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 98.44 | 33.39 | -66.08% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 109.24 | 42.87 | -60.70% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 30.81 | 14.58 | -52.78% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 146,657 | 132,616 | -9.87% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 55.06 | 35.74 | -34.56% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 602 | 482 | -20.24% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 322,305 | 294,356 | -9.06% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 321,437 | 310,545 | -3.59% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 326,300 | 298,836 | -9.12% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 218,011 | 191,846 | -12.33% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 209,616 | 199,052 | -4.84% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 214,325 | 197,550 | -8.09% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read after failure | 411.43 | 215.96 | -47.58% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after failure | 316.76 | 169.02 | -46.26% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after failure | 322.07 | 175.32 | -45.75% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 182,058 | 164,714 | -9.92% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 187,059 | 164,999 | -12.01% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 213,838 | 175,384 | -18.53% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 183,790 | 161,912 | -11.20% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response | 251,365 | 222,151 | -11.03% | 3 / 0 | 32,799 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 pair response | 172,133 | 153,139 | -10.42% | 3 / 0 | 6,031 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 mixed response | 246,396 | 214,345 | -13.26% | 5 / 0 | 24,608 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16385 B | 238,099 | 203,761 | -15.24% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 460,936 | 394,030 | -13.33% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 503,550 | 428,701 | -14.83% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 5,323,506 | 3,016,836 | -43.32% | 116 / 4 | 31,235.06 / 8,634 | 8.62 / 0 | 2,851.38 / 0 |
| TLS 1.3 resumed | 2,942,205 | 1,973,332 | -30.33% | 124 / 4 | 30,611 / 8,672 | 14.81 / 0 | 5,565.12 / 0 |
| TLS 1.3 64 B | 142,006 | 129,162 | -9.56% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 228,719 | 194,086 | -15.03% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 137,860 | 126,031 | -8.39% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 285,271 | 269,577 | -5.09% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 97.02 | 33.44 | -65.43% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 107.55 | 42.87 | -60.17% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 30.76 | 14.58 | -52.66% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 147,573 | 132,849 | -10.04% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 54.61 | 35.74 | -34.22% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 575 | 460 | -20.18% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 335,231 | 297,820 | -10.76% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 334,127 | 314,681 | -6.27% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 333,101 | 302,011 | -9.51% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 222,285 | 200,938 | -10.03% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 230,825 | 208,309 | -9.75% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 218,372 | 200,928 | -7.08% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read after failure | 412.55 | 216.20 | -47.48% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after failure | 319.85 | 169.10 | -46.68% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after failure | 324.37 | 170.87 | -46.32% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 188,811 | 171,388 | -8.60% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 192,447 | 170,915 | -10.40% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 223,736 | 177,191 | -19.71% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 193,633 | 173,669 | -10.87% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 267,128 | 227,738 | -15.42% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 full response | 261,397 | 230,646 | -12.07% | 3 / 0 | 32,792 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 pair response | 172,386 | 154,470 | -10.64% | 3 / 0 | 6,024 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 mixed response | 249,969 | 216,770 | -12.92% | 5 / 0 | 24,601 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16385 B | 237,053 | 203,377 | -13.35% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 450,424 | 403,932 | -10.83% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 491,172 | 436,085 | -11.90% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 585,211 | 508,647 | -12.78% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 tickets, single | 3,366,252 | 2,483,478 | -27.91% | 113 / 4 | 29,846 / 8,672 | 15.19 / 0 | 5,625.88 / 0 |
| TLS 1.3 tickets, burst | 4,094,717 | 2,461,281 | -40.17% | 234 / 4 | 38,261 / 8,672 | 15 / 0 | 5,593.88 / 0 |
| TLS 1.3 tickets, stateless | 3,440,992 | 2,521,342 | -28.39% | 146 / 5 | 33,165 / 8,960 | 15.06 / 0 | 5,600.5 / 0 |
| TLS 1.2 renewal, AES-128 | 3,658,214 | 1,792,601 | -51.07% | 72 / 4 | 24,046 / 7,968 | 9.22 / 0 | 2,995.94 / 0 |
| TLS 1.2 renewal, AES-256 | 3,710,346 | 1,794,852 | -51.47% | 72 / 4 | 24,110 / 7,968 | 9.12 / 0 | 2,956.19 / 0 |
| TLS 1.2 renewal, ChaCha20 | 3,690,399 | 1,822,262 | -50.51% | 72 / 4 | 24,102 / 7,968 | 8.91 / 0 | 2,909.75 / 0 |
| TLS 1.2 renewal, empty renewal | 3,747,413.88 | 1,861,085.75 | -50.46% | 71 / 4 | 23,886 / 7,968 | 9.12 / 0 | 2,978.19 / 0 |

## Scope

All 254 native-only networking tests, 255 default and 255 dual-feature tests passed on Windows x64. The Windows 7 x64 target passed 248 unit tests on the development host. Cargo checked native DeadSync on Windows x64 and the native library on Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64.

Rustls remains the production default. The native builder does not provide Rustls-specific cryptographic providers, custom verifiers or client identities. These results cover the cases and workloads above.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --configuration --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
py tools/tls-reference/run.py --require-candidate --tickets --pairs 48
py tools/tls-reference/run.py --require-candidate --renewal --pairs 48
```
