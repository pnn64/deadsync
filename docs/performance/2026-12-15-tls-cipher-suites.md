# Cipher suite selection in the shared TLS builder

The [native connector](../../crates/deadlib-net/src/tls/client/connector.rs) and [Rustls builder](../../tools/tls-reference/tls_config.rs) accept an ordered list of TLS cipher suite IDs. Omitting `cipher_suites` preserves the default selection. Passing an empty list, a duplicate ID or an unsupported suite returns `InvalidInput`. Only versions represented in the list are advertised. The server chooses from the offered suites.

This example limits the client to the three built-in TLS 1.3 suites.

```rust
use deadlib_net::TlsConfigBuilder;

let config = TlsConfigBuilder::default()
    .cipher_suites(&[0x1302, 0x1301, 0x1303])?
    .build();
```

| Protocol and authentication | AES-128-GCM | AES-256-GCM | ChaCha20-Poly1305 |
| --- | --- | --- | --- |
| TLS 1.3 | 0x1301 | 0x1302 | 0x1303 |
| TLS 1.2 ECDHE-ECDSA | 0xc02b | 0xc02c | 0xcca9 |
| TLS 1.2 ECDHE-RSA | 0xc02f | 0xc030 | 0xcca8 |

## Implementation and coverage

The [native client](../../crates/deadlib-net/src/tls/hello/mod.rs) encodes the list once per configuration. The default list lives in static storage. A custom list uses one box shared by all connections that use the connector. The [ClientHello writer](../../crates/deadlib-net/src/tls/hello/client.rs) includes version-specific extensions and the TLS 1.2 renegotiation signal only when applicable. [TLS 1.2-only clients](../../crates/deadlib-net/src/tls/client/handshake.rs) skip TLS 1.3 key generation.

The [response parser](../../crates/deadlib-net/src/tls/hello/server.rs) checks the selected protocol and cipher suite against the actual offer. A TLS 1.2-only client rejects a HelloRetryRequest as an unexpected message, matching the Rustls error and alert. It accepts a TLS 1.2 downgrade marker when TLS 1.3 was never offered. The default dual-version client still rejects that marker.

The [comparison suite](../../tools/tls-reference/keyshare13/suites.rs) includes 5 builder validation checks, 28 ClientHello comparisons, 64 loopback handshake comparisons, 3 successful TLS 1.3 retries and 9 comparisons of rejection errors and alerts. It compares suite order, session ID length and extension contents while ignoring random bytes and randomized extension order. The server reports the negotiated suite and handshake kind. All 109 comparisons passed in native-only debug with a P-256 peer and in dual-feature release with P-256 and RSA peers.

[Unit tests](../../crates/deadlib-net/src/tls/hello/tests.rs) check encoding and suite membership for all 511 nonempty subsets in default order. [The entropy test](../../crates/deadlib-net/src/tls/client/tests/entropy.rs) checks that the first TLS 1.2-only offer needs no key share randomness.

## Windows x64 release results

The native client used fewer cycles in 98 of 100 workloads and tied in 2. Both ties were empty reads with buffered plaintext. Compared with Rustls, none increased the number of Rust allocations, allocated bytes, reallocations or growth.

Across the twelve new cases the native client used 6.3% to 73.0% fewer cycles and four allocations with zero growth per handshake. Rustls used 55 to 124 allocations. Compared with the [preceding native build](2026-12-15-tls-client-clock.md), the optional suite list increased the measured private-root and extended-root configuration sizes by eight bytes. The repeated handshakes, HTTPS, WSS and stream operations showed no change in native allocation count, allocated bytes, reallocations or growth.

The first complete stream run measured an empty read with buffered TLS 1.3 plaintext 4.65% slower. Both clients? cycle counts rose partway through the run. Two further complete runs with the same executable each showed a tie for that case. Across all 144 pairs, both clients took a median 4.29 cycles per empty buffered read for each TLS version.

The twelve new workloads cover full and resumed connections for each version and cipher. TLS 1.2 offers both supported authentication types for one cipher. TLS 1.3 offers a single suite. The timed operation includes opening the connection, negotiating and exchanging one byte in each direction. Configuration is outside the timings. Windows reported a local socket address conflict (10048) in the first stream timing run. The table excludes the partial run and uses the complete rerun with the same executable. The remaining workloads repeat the [client clock, configuration, application and stream measurements](2026-12-15-tls-client-clock.md).

Cycle columns show median client-thread cycles per operation with a P-256 peer. Configuration and application timings use 48 alternating pairs each. All 66 stream workloads use 144 pairs, pooled from three complete runs of 48 pairs. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Replace root, truncated DER | 553 | 453 | -17.75% | 3 / 3 | 176 / 96 | 0 / 0 | 0 / 0 |
| Add root, truncated DER | 1,635 | 315 | -80.63% | 3 / 2 | 8,240 / 56 | 0 / 0 | 0 / 0 |
| Replace root, unsupported version | 741 | 474 | -35.85% | 3 / 3 | 176 / 96 | 0 / 0 | 0 / 0 |
| Add root, unsupported version | 1,940 | 332 | -82.35% | 3 / 2 | 8,240 / 56 | 0 / 0 | 0 / 0 |
| Replace root, algorithm mismatch | 829 | 499 | -39.81% | 4 / 3 | 248 / 96 | 0 / 0 | 0 / 0 |
| Add root, algorithm mismatch | 1,918 | 354 | -81.58% | 4 / 2 | 8,312 / 56 | 0 / 0 | 0 / 0 |
| Replace root, duplicate extension | 1,159 | 599 | -48.30% | 4 / 3 | 248 / 96 | 0 / 0 | 0 / 0 |
| Add root, duplicate extension | 2,254 | 458 | -79.70% | 4 / 2 | 8,312 / 56 | 0 / 0 | 0 / 0 |
| Private roots | 4,104 | 1,314 | -68.01% | 18 / 6 | 15,954 / 362 | 0 / 0 | 0 / 0 |
| Extended roots | 4,993 | 948 | -80.92% | 15 / 4 | 23,956 / 434 | 0 / 0 | 0 / 0 |
| TLS 1.2 full handshake, private CA and ALPN | 11,476,366 | 3,201,490 | -72.16% | 100 / 4 | 27,025.81 / 7,824 | 13.5 / 0 | 3,206.75 / 0 |
| TLS 1.2 full handshake, custom clock | 11,123,080 | 3,069,131 | -72.92% | 90 / 4 | 26,821.19 / 7,808 | 13.56 / 0 | 3,209.06 / 0 |
| TLS 1.2 only, AES-128-GCM, full | 8,395,820 | 2,294,626 | -72.73% | 76 / 4 | 14,945.25 / 7,808 | 9 / 0 | 562 / 0 |
| TLS 1.2 only, AES-256-GCM, full | 8,435,604 | 2,280,605 | -72.97% | 76 / 4 | 15,009.25 / 7,808 | 9 / 0 | 562 / 0 |
| TLS 1.2 only, ChaCha20-Poly1305, full | 8,506,997 | 2,341,489 | -72.56% | 76 / 4 | 15,000.81 / 7,808 | 9 / 0 | 562 / 0 |
| TLS 1.2 resumed handshake, private CA and ALPN | 3,332,202 | 1,525,964 | -54.49% | 79 / 4 | 23,107 / 7,824 | 8.44 / 0 | 2,781.44 / 0 |
| TLS 1.2 resumed handshake, custom clock | 3,460,610 | 1,550,795 | -54.34% | 69 / 4 | 22,902 / 7,808 | 8.5 / 0 | 2,795.44 / 0 |
| TLS 1.2 only, AES-128-GCM, resumed | 1,330,198 | 1,254,800 | -6.28% | 55 / 4 | 11,122 / 7,808 | 5 / 0 | 304 / 0 |
| TLS 1.2 only, AES-256-GCM, resumed | 1,404,828 | 1,304,955 | -6.89% | 55 / 4 | 11,186 / 7,808 | 5 / 0 | 304 / 0 |
| TLS 1.2 only, ChaCha20-Poly1305, resumed | 1,503,657 | 1,393,633 | -7.99% | 55 / 4 | 11,178 / 7,808 | 5 / 0 | 304 / 0 |
| TLS 1.3 full handshake, private CA and ALPN | 5,075,388 | 2,947,199 | -42.16% | 126 / 4 | 31,440.03 / 8,650 | 8.53 / 0 | 2,838.38 / 0 |
| TLS 1.3 full handshake, custom clock | 5,164,478 | 2,977,408 | -42.67% | 116 / 4 | 31,235.16 / 8,634 | 8.5 / 0 | 2,833.75 / 0 |
| TLS 1.3 only, AES-128-GCM, full | 5,259,083 | 3,091,274 | -41.58% | 116 / 4 | 30,803.03 / 8,634 | 6.38 / 0 | 2,725.12 / 0 |
| TLS 1.3 only, AES-256-GCM, full | 5,282,460 | 3,250,630 | -39.14% | 116 / 4 | 31,138.81 / 8,634 | 6.25 / 0 | 2,718.12 / 0 |
| TLS 1.3 only, ChaCha20-Poly1305, full | 5,364,717 | 3,265,282 | -39.89% | 116 / 4 | 30,771.03 / 8,634 | 6.28 / 0 | 2,711.31 / 0 |
| TLS 1.3 resumed handshake, private CA and ALPN | 2,544,142 | 1,673,468 | -33.96% | 134 / 4 | 30,816 / 8,688 | 15.25 / 0 | 5,638.12 / 0 |
| TLS 1.3 resumed handshake, custom clock | 2,653,042 | 1,742,802 | -33.40% | 124 / 4 | 30,611 / 8,672 | 15.19 / 0 | 5,627.38 / 0 |
| TLS 1.3 only, AES-128-GCM, resumed | 2,766,578 | 1,944,660 | -28.96% | 124 / 4 | 30,083 / 8,672 | 12.44 / 0 | 5,408.62 / 0 |
| TLS 1.3 only, AES-256-GCM, resumed | 3,115,199 | 2,339,623 | -25.58% | 124 / 4 | 30,515 / 8,672 | 12.62 / 0 | 5,487 / 0 |
| TLS 1.3 only, ChaCha20-Poly1305, resumed | 3,339,061 | 2,624,012 | -20.81% | 124 / 4 | 30,051 / 8,672 | 12.38 / 0 | 5,416.38 / 0 |
| TLS 1.2 HTTPS | 153,588 | 146,403 | -5.16% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 136,056 | 125,750 | -8.25% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 155,968 | 146,163 | -6.15% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 136,378 | 125,660 | -7.09% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full | 11,025,458 | 2,946,760 | -73.35% | 90 / 4 | 26,821.06 / 7,808 | 13.47 / 0 | 3,194.75 / 0 |
| TLS 1.2 resumed | 3,554,089 | 1,667,679 | -53.56% | 69 / 4 | 22,902 / 7,808 | 8.31 / 0 | 2,768.44 / 0 |
| TLS 1.2 64 B | 140,723 | 129,052 | -8.68% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 225,660 | 193,894 | -14.11% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 140,031 | 128,390 | -8.10% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 261,668 | 251,489 | -3.97% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 155.19 | 34.19 | -77.98% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 174.08 | 42.23 | -75.17% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 30.01 | 14.58 | -51.25% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 146,386 | 130,215 | -10.59% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 53.86 | 35.80 | -33.53% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 629 | 479 | -23.80% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 322,812 | 294,662 | -8.41% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 324,520 | 316,162 | -2.62% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 329,778 | 304,213 | -8.32% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 216,108 | 191,051 | -10.63% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 218,413 | 204,557 | -6.04% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 219,092 | 194,326 | -11.28% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read after failure | 460.94 | 219.63 | -50.69% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after failure | 335.65 | 179.58 | -45.87% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after failure | 339.00 | 175.50 | -47.98% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 189,034 | 168,854 | -10.76% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 192,412 | 170,750 | -11.75% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 221,229 | 178,073 | -18.99% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 196,610 | 171,539 | -12.13% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response | 260,745 | 232,526 | -10.51% | 3 / 0 | 32,799 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 pair response | 174,523 | 155,656 | -10.45% | 3 / 0 | 6,031 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 mixed response | 241,200 | 212,112 | -11.87% | 5 / 0 | 24,608 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16385 B | 232,667 | 201,309 | -13.20% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 446,511 | 392,860 | -12.07% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 482,145 | 419,975 | -12.54% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,834,680 | 2,425,640 | -49.58% | 116 / 4 | 31,234.91 / 8,634 | 8.47 / 0 | 2,825.38 / 0 |
| TLS 1.3 resumed | 2,789,351 | 1,911,324 | -32.10% | 124 / 4 | 30,611 / 8,672 | 15.19 / 0 | 5,625.12 / 0 |
| TLS 1.3 64 B | 139,822 | 128,480 | -8.19% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 227,807 | 194,978 | -14.54% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 138,909 | 126,295 | -8.31% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 294,267 | 282,088 | -4.93% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 154.47 | 34.24 | -78.21% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 174.51 | 42.82 | -75.38% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 30.22 | 14.58 | -51.60% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 148,790 | 132,983 | -10.36% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 53.80 | 35.80 | -32.63% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 634 | 487 | -22.70% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 327,422 | 299,865 | -8.32% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 333,894 | 319,657 | -4.26% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 334,583 | 301,267 | -9.64% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 214,427 | 195,180 | -9.76% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 222,432 | 203,699 | -7.22% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 217,915 | 197,235 | -9.49% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read after failure | 449.48 | 217.70 | -50.06% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after failure | 338.49 | 175.69 | -47.50% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after failure | 341.12 | 175.99 | -48.21% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 188,122 | 168,449 | -10.29% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 190,722 | 168,796 | -11.32% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 223,633 | 178,776 | -20.11% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 194,772 | 170,284 | -12.40% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 263,938 | 222,182 | -15.67% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 full response | 261,473 | 229,710 | -12.43% | 3 / 0 | 32,792 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 pair response | 175,257 | 154,267 | -11.13% | 3 / 0 | 6,024 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 mixed response | 245,284 | 212,877 | -13.50% | 5 / 0 | 24,601 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16385 B | 232,711 | 196,693 | -15.76% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 457,092 | 392,980 | -14.22% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 489,794 | 431,355 | -11.76% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 581,157 | 501,468 | -13.67% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |

## Configuration cost

The four additional measurements below time constructing, wrapping in an Arc and dropping a configuration with the shipped roots. They use the same release library and [cycle](../../tools/serial-reference/cycles.rs) and [allocation](../../tools/serial-reference/allocations.rs) counters as the handshake suite, in a separate local driver with 48 pairs of 1,024 builds and 1,000 instrumented builds per side. These rows are excluded from the 100-workload total. Neither builder reallocated or grew a buffer in these cases.

| Cipher suite list | Rustls cycles | Native cycles | Change | Allocations | Bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default | 3,577 | 346 | -90.33% | 13 / 2 | 23,762 / 152 |
| TLS 1.2 | 4,848 | 566 | -88.32% | 19 / 3 | 24,148 / 177 |
| TLS 1.3 | 4,806 | 560 | -88.35% | 19 / 3 | 24,164 / 177 |
| Mixed | 5,235 | 788 | -84.93% | 19 / 3 | 24,260 / 177 |

The TLS 1.2 list contains 0xc02b and 0xc02f. The TLS 1.3 list uses the order in the example above. The mixed list includes all nine IDs in a different order. Explicit selection adds one 25-byte allocation to the native configuration.

## Scope

All 257 native-only networking tests, 258 default and 258 dual-feature tests passed on Windows x64. The Windows 7 x64 target passed 251 unit tests on the development host. Cargo checked native DeadSync on Windows x64 and the native library on Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64.

Rustls remains the production default. The native builder does not provide Rustls-specific cryptographic providers, custom verifiers or client identities. These results cover the cases and workloads above.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --configuration --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
```
