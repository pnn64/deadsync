# DeadSync production TLS

DeadSync uses [deadlib-net](../../crates/deadlib-net/src/lib.rs) for HTTPS, encrypted proxy tunnels, and secure WebSockets on all targets. The default connector is initialized lazily and shares its session cache across protocols. The [112 shipped trust anchors](../../crates/deadlib-net/src/http/anchors.in) are unchanged.

The former `rustls` and `native-tls` features and their forwarding entries have been removed. The [configuration builder](../../crates/deadlib-net/src/tls/client/connector.rs) still supports shared configurations via `HttpAgent::config_builder().tls_config(...)` and `websocket::client_with_tls_config`. Callers outside DeadSync that previously supplied `Arc<rustls::ClientConfig>` must build an `Arc<deadlib_net::TlsClientConfig>` with `deadlib_net::TlsConfigBuilder`. DeadSync uses the default configuration. Existing TLS log targets and error text remain compatible.

The production lockfile lost 22 package versions and gained none against `da830988f`. Both Windows application dependency trees contain only local crates plus rssp, rssp-core and null-or-die-core from Git. The [reference workspace](../../tools/tls-reference/Cargo.toml) keeps Rustls 0.23.49 for comparison. Its [adapter](../../tools/tls-reference/reference_net.rs) compiles the application's HTTP and WebSocket code against Rustls. The production library has no dependency on that workspace.

## Verification

- The Windows x64 network suite passed 257 tests including integration tests and a doctest. The Windows 7 target passed 1,022 tests on the current Windows host, including 256 network tests, 753 online and updater library tests and 13 updater integration tests. The five offline reference tests passed, including the trust snapshot fingerprint.
- The online and updater libraries passed 753 regular tests. A separate anonymous Twitch join passed for both targets without sending chat. Both clients completed TLS handshakes with api.github.com, github.com, irc-ws.chat.twitch.tv, api.arrowcloud.dance and stepmaniaonline.net.
- Optimized P-256 and RSA fixtures passed for TLS 1.2 and 1.3, including pooled HTTPS, CONNECT through an HTTPS proxy, WebSocket upgrade, cross-protocol resumption, certificate checks, retries, and interrupted reads and writes.
- The network crate passed compile checks on Windows x86 and ARM64, Linux and FreeBSD x64, and macOS ARM64. Clippy passed for the network crate and primary comparison binary.
- The architecture suite passed 265 of 267 tests, including the HTTP/TLS and logging boundaries. Both failures also reproduced using the tests and sources from `da830988f`. One expects twox-hash in the notefield manifest and one checks the Simply Love compositor.

These checks cover DeadSync's client usage. They do not establish equivalence for arbitrary Rustls APIs or constitute an independent cryptographic review.

## Release builds

Both releases used the normal optimization level 3 and LTO. Both executables were checked for x64 PE headers, fresh build times and dependency lists containing the native connector and built-in anchors. The Windows 7 startup import check passed with 17 DLL imports. An actual Windows 7 installation was unavailable.

| Target | Build time | Bytes | SHA-256 |
| --- | ---: | ---: | --- |
| Windows x64 | 18m 48s | 53,768,192 | `96a6f8a0029b323287d024367e2121e1dab741e6abadcb6112376ddf088e62b7` |
| Windows 7 x64 | 18m 16s | 53,236,736 | `225354543458e255c95a5971e5d827ae68377f9cf14238c912dbee2a90afa06a` |

```powershell
cargo build --locked --offline --release -p deadsync --bin deadsync --target-dir target/native-tls
cargo +nightly build '-Zbuild-std=std,panic_abort' --locked --offline --release --target x86_64-win7-windows-msvc -p deadsync --bin deadsync --target-dir target/native-tls-win7
scripts/check-win7-imports.ps1 -Path target/native-tls-win7/x86_64-win7-windows-msvc/release/deadsync.exe
```

## Measurements

The native client used fewer cycles in 98 of 100 workloads. Empty buffered reads tied at 4.29 cycles for both protocol versions. Allocation counts fell in 86 workloads and were unchanged in the others. Native reallocation growth was zero throughout. No workload increased allocated bytes or reallocation count.

Pooled HTTPS used 5.13?5.78% fewer cycles and four allocations per request, down from six. Twitch-style WSS exchanges used 7.30?8.53% fewer cycles and zero allocations, down from two. These loopback measurements ran while the application releases were compiling. The paired comparisons measure client CPU cost, not internet latency.

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Replace root, truncated DER | 563 | 550 | -2.38% | 3 / 3 | 176 / 96 | 0 / 0 | 0 / 0 |
| Add root, truncated DER | 1,661 | 410 | -75.36% | 3 / 2 | 8,240 / 56 | 0 / 0 | 0 / 0 |
| Replace root, unsupported version | 748 | 567 | -24.26% | 3 / 3 | 176 / 96 | 0 / 0 | 0 / 0 |
| Add root, unsupported version | 1,845 | 430 | -76.67% | 3 / 2 | 8,240 / 56 | 0 / 0 | 0 / 0 |
| Replace root, algorithm mismatch | 841 | 590 | -29.92% | 4 / 3 | 248 / 96 | 0 / 0 | 0 / 0 |
| Add root, algorithm mismatch | 1,944 | 456 | -76.60% | 4 / 2 | 8,312 / 56 | 0 / 0 | 0 / 0 |
| Replace root, duplicate extension | 1,169 | 705 | -39.71% | 4 / 3 | 248 / 96 | 0 / 0 | 0 / 0 |
| Add root, duplicate extension | 2,255 | 570 | -74.71% | 4 / 2 | 8,312 / 56 | 0 / 0 | 0 / 0 |
| Private roots | 4,104 | 1,315 | -68.02% | 18 / 6 | 15,954 / 362 | 0 / 0 | 0 / 0 |
| Extended roots | 4,968 | 949 | -80.88% | 15 / 4 | 23,956 / 434 | 0 / 0 | 0 / 0 |
| TLS 1.2 full handshake, private CA and ALPN | 10,910,851 | 2,933,618 | -73.05% | 100 / 4 | 27,027.75 / 7,824 | 13.66 / 0 | 3,226.75 / 0 |
| TLS 1.2 full handshake, custom clock | 10,975,603 | 2,918,308 | -73.32% | 90 / 4 | 26,822.81 / 7,808 | 13.34 / 0 | 3,173.88 / 0 |
| TLS 1.2 only, AES-128-GCM, full | 8,752,508 | 2,607,358 | -70.23% | 76 / 4 | 14,946.81 / 7,808 | 9 / 0 | 562 / 0 |
| TLS 1.2 only, AES-256-GCM, full | 8,715,549 | 2,605,136 | -70.45% | 76 / 4 | 15,011 / 7,808 | 9 / 0 | 562 / 0 |
| TLS 1.2 only, ChaCha20-Poly1305, full | 8,793,444 | 2,645,716 | -70.05% | 76 / 4 | 15,002.81 / 7,808 | 9 / 0 | 562 / 0 |
| TLS 1.2 resumed handshake, private CA and ALPN | 3,647,075 | 1,804,647 | -50.68% | 79 / 4 | 23,109 / 7,824 | 8.56 / 0 | 2,793.75 / 0 |
| TLS 1.2 resumed handshake, custom clock | 3,806,926 | 1,860,674 | -50.91% | 69 / 4 | 22,904 / 7,808 | 8.69 / 0 | 2,819.94 / 0 |
| TLS 1.2 only, AES-128-GCM, resumed | 1,649,378 | 1,484,149 | -9.73% | 55 / 4 | 11,124 / 7,808 | 5 / 0 | 304 / 0 |
| TLS 1.2 only, AES-256-GCM, resumed | 1,798,995 | 1,572,800 | -11.20% | 55 / 4 | 11,188 / 7,808 | 5 / 0 | 304 / 0 |
| TLS 1.2 only, ChaCha20-Poly1305, resumed | 1,102,494 | 1,037,110 | -5.43% | 55 / 4 | 11,180 / 7,808 | 5 / 0 | 304 / 0 |
| TLS 1.3 full handshake, private CA and ALPN | 4,563,734 | 2,208,801 | -51.59% | 126 / 4 | 31,443.06 / 8,650 | 8.41 / 0 | 2,820.75 / 0 |
| TLS 1.3 full handshake, custom clock | 4,644,044 | 2,332,874 | -50.03% | 116 / 4 | 31,238.19 / 8,634 | 8.47 / 0 | 2,824.88 / 0 |
| TLS 1.3 only, AES-128-GCM, full | 4,684,569 | 2,432,553 | -48.11% | 116 / 4 | 30,805.84 / 8,634 | 6.34 / 0 | 2,736.56 / 0 |
| TLS 1.3 only, AES-256-GCM, full | 4,711,732 | 2,414,500 | -48.53% | 116 / 4 | 31,141.88 / 8,634 | 6.44 / 0 | 2,745.88 / 0 |
| TLS 1.3 only, ChaCha20-Poly1305, full | 4,862,584 | 2,496,950 | -48.24% | 116 / 4 | 30,773.84 / 8,634 | 6.38 / 0 | 2,719.62 / 0 |
| TLS 1.3 resumed handshake, private CA and ALPN | 2,980,124 | 2,140,180 | -29.51% | 134 / 4 | 30,819 / 8,688 | 15.12 / 0 | 5,619.88 / 0 |
| TLS 1.3 resumed handshake, custom clock | 3,141,127 | 2,211,792 | -28.24% | 124 / 4 | 30,614 / 8,672 | 14.75 / 0 | 5,583 / 0 |
| TLS 1.3 only, AES-128-GCM, resumed | 2,660,368 | 1,758,442 | -31.20% | 124 / 4 | 30,086 / 8,672 | 12.69 / 0 | 5,459.62 / 0 |
| TLS 1.3 only, AES-256-GCM, resumed | 2,725,559 | 1,868,466 | -31.39% | 124 / 4 | 30,518 / 8,672 | 13 / 0 | 5,512.88 / 0 |
| TLS 1.3 only, ChaCha20-Poly1305, resumed | 2,862,006 | 2,082,671 | -26.65% | 124 / 4 | 30,054 / 8,672 | 12.44 / 0 | 5,416.25 / 0 |
| TLS 1.2 HTTPS | 158,956 | 149,867 | -5.78% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 138,035 | 125,770 | -8.53% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 154,610 | 145,601 | -5.13% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 132,983 | 123,321 | -7.30% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full | 11,084,009 | 2,972,469 | -73.00% | 90 / 4 | 26,822.81 / 7,808 | 13.47 / 0 | 3,195.69 / 0 |
| TLS 1.2 resumed | 3,754,602 | 1,788,952 | -52.54% | 69 / 4 | 22,904 / 7,808 | 8.56 / 0 | 2,792.56 / 0 |
| TLS 1.2 64 B | 133,089 | 124,645 | -7.33% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 223,472 | 190,831 | -14.72% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 136,220 | 125,118 | -7.84% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 263,129 | 253,701 | -4.24% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 101.77 | 34.19 | -66.31% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 111.92 | 46.22 | -58.42% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 29.85 | 16.13 | -45.86% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 144,705 | 129,388 | -10.94% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 54.61 | 36.55 | -32.63% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 580 | 466 | -19.60% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 309,251 | 282,514 | -8.68% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 318,717 | 305,825 | -4.18% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 317,304 | 288,348 | -8.72% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 203,380 | 184,651 | -9.69% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 206,892 | 195,948 | -5.76% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 204,149 | 184,456 | -9.58% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read after failure | 424.75 | 220.22 | -48.94% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after failure | 326.20 | 178.64 | -45.30% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after failure | 317.81 | 175.45 | -45.37% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 179,465 | 163,507 | -8.77% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 183,787 | 161,178 | -12.48% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 207,455 | 168,802 | -18.50% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 189,631 | 164,961 | -12.79% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response | 248,261 | 220,766 | -10.99% | 3 / 0 | 32,799 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 pair response | 165,935 | 147,453 | -11.33% | 3 / 0 | 6,031 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 mixed response | 231,816 | 202,304 | -12.87% | 5 / 0 | 24,608 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16385 B | 218,660 | 187,546 | -14.38% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 431,890 | 381,975 | -11.64% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 468,626 | 410,372 | -12.44% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,836,600 | 2,715,215 | -44.43% | 116 / 4 | 31,238.09 / 8,634 | 8.47 / 0 | 2,824.5 / 0 |
| TLS 1.3 resumed | 2,834,815 | 2,010,428 | -29.47% | 124 / 4 | 30,614 / 8,672 | 14.88 / 0 | 5,586.38 / 0 |
| TLS 1.3 64 B | 133,648 | 123,603 | -7.45% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 217,915 | 186,606 | -14.29% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 132,585 | 122,251 | -7.88% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 281,941 | 267,210 | -5.15% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 98.50 | 34.19 | -65.16% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 109.80 | 45.98 | -57.79% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 29.80 | 16.13 | -45.95% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 141,207 | 127,725 | -9.88% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 53.86 | 36.55 | -32.38% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 589 | 464 | -21.12% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 311,080 | 285,381 | -8.26% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 320,045 | 305,818 | -4.33% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 313,947 | 284,702 | -9.45% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 204,848 | 187,528 | -7.80% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 218,701 | 195,808 | -9.79% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 201,954 | 185,604 | -8.18% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read after failure | 417.94 | 218.99 | -48.09% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after failure | 326.25 | 178.40 | -45.36% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after failure | 317.27 | 175.40 | -44.93% | 2 / 1 | 104 / 40 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 177,908 | 158,235 | -10.77% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 182,147 | 160,077 | -12.10% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 210,168 | 169,749 | -19.24% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 184,236 | 161,216 | -12.52% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 252,473 | 211,447 | -16.20% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 full response | 247,301 | 218,310 | -11.64% | 3 / 0 | 32,792 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 pair response | 166,059 | 146,115 | -11.75% | 3 / 0 | 6,024 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 mixed response | 232,903 | 201,937 | -13.03% | 5 / 0 | 24,601 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16385 B | 226,726 | 195,482 | -14.38% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 428,533 | 389,455 | -9.06% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 469,829 | 410,283 | -13.04% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 563,323 | 476,414 | -15.41% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |

## Reproduction

The comparison tool uses temporary local certificates and peers. The last two tests separately require internet access.

```powershell
cargo test --locked --offline -p deadlib-net
cargo test --locked --offline -p deadsync-online -p deadsync-updater --lib
cargo test --locked --offline --manifest-path tools/tls-reference/Cargo.toml --target-dir target/tls-check --bin tls-reference
py tools/tls-reference/run.py --require-candidate --pairs 48 --configuration
py tools/tls-reference/run.py --require-candidate --pairs 48 --applications
py tools/tls-reference/run.py --require-candidate --pairs 48 --writes
cargo test --locked --offline --manifest-path tools/tls-reference/Cargo.toml --target-dir target/tls-check --bin tls-reference service_handshakes -- --ignored --nocapture
cargo test --locked --offline -p deadsync-online --lib twitch_live_anonymous_join -- --ignored
```
