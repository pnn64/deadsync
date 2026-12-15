# TLS response read sizes

After a 32 KiB response, the server sent two 3,000-byte records. Rustls 0.23.49 returned 3,000 bytes twice. The native client returned all 6,000 bytes at once. The native client had enlarged its receive buffer for the earlier response and passed the entire allocation to the socket.

The [native record reader](../../crates/deadlib-net/src/tls/client/wire.rs) now tracks how much space to offer the transport independently of its allocation. It requests 4,096 bytes when the input buffer is empty. With a partial record it preserves the previous window and allows room for another 4,096 bytes, up to 18,437 bytes including the header. The next read with no remaining wire bytes resets the window. Retaining the allocation lets subsequent large records reuse that space.

## Verification

The [loopback comparison](../../tools/tls-reference/coalesced.rs) sends ten sequences of records on one connection. It checks every transport buffer length, every application read length and the returned payload. The first transport delivery is unrestricted or limited to 1, 4, 5, 127 or 4,095 bytes. The first caller buffer holds up to 0, 1, 4,096 or 32,768 bytes. Both TLS versions passed all 240 cases per fixture with P-256 and RSA peers in release mode. The native-only debug build also passed against P-256.

The [native tests](../../crates/deadlib-net/src/tls/client/tests.rs) repeat the original failure with different bytes in adjacent records. They also interrupt a 4,500-byte record at 4,096 bytes with a timeout and check the next two reads. The native-only library passed 243 tests on Windows x64, including 237 unit tests. Those 237 also passed when compiled for Windows 7 x64 and executed on the development host. Cargo checked the native DeadSync binary on Windows x64 and the native library on Windows x86 and ARM64, Linux x64, FreeBSD x64 and macOS ARM64.

## Windows x64 release results

The native client used fewer cycles in 80 of 82 workloads. The 2 ties were empty reads with buffered plaintext. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

Across the six new response workloads the native client used 11.0% to 14.8% fewer cycles. After warmup, it allocated and grew zero bytes per exchange. Rustls made three to five allocations and grew buffers by 4,096 to 28,672 bytes per exchange. The native receive buffer can retain 18,437 bytes after reading a large application record. The warm measurements exclude its initial growth.

The new benchmarks use 32 requests per batch on established connections. The full response has two 16,384-byte records. The pair has two 3,000-byte records. The mixed response puts one byte on either side of records containing 8,191 and 16,384 bytes. Each exchange consumes the entire response, verifies the payload and compares the sequence of read sizes with the reference. The other workloads repeat the [established stream and application comparisons](2026-12-14-tls-write-zero.md).

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,339,740 | 2,727,206 | -73.89% | 90 / 4 | 26,819.38 / 7,760 | 13.47 / 0 | 3,191.62 / 0 |
| TLS 1.2 resumed | 3,197,127 | 1,434,020 | -55.31% | 69 / 4 | 22,900 / 7,760 | 8.53 / 0 | 2,801 / 0 |
| TLS 1.2 64 B | 131,542 | 121,390 | -7.32% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 220,436 | 189,319 | -14.37% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 133,549 | 122,526 | -8.16% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 256,023 | 240,400 | -6.03% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 99.84 | 35.74 | -64.12% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 108.68 | 48.39 | -55.48% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 30.22 | 16.08 | -46.71% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 143,344 | 127,955 | -11.39% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 54.18 | 38.16 | -29.62% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 570 | 472 | -17.39% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 309,979 | 282,833 | -8.88% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 323,220 | 309,564 | -3.61% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 324,795 | 299,820 | -7.95% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 read after zero write | 211,437 | 187,511 | -10.29% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 write after zero write | 214,256 | 201,230 | -5.73% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 flush after zero write | 209,623 | 184,919 | -11.70% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 2 records | 181,811 | 164,803 | -10.52% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 189,123 | 165,194 | -12.60% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 219,102 | 172,091 | -20.81% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 190,660 | 165,863 | -13.38% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full response | 251,105 | 219,997 | -12.56% | 3 / 0 | 32,799 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 pair response | 167,084 | 147,857 | -11.58% | 3 / 0 | 6,031 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 mixed response | 235,596 | 202,688 | -14.06% | 5 / 0 | 24,608 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16385 B | 224,007 | 192,035 | -14.33% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 440,197 | 390,096 | -10.46% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 473,095 | 416,481 | -12.15% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,717,631 | 2,269,027 | -52.36% | 116 / 4 | 31,231.81 / 8,586 | 8.53 / 0 | 2,830.44 / 0 |
| TLS 1.3 resumed | 2,630,022 | 1,710,070 | -35.28% | 124 / 4 | 30,608 / 8,624 | 14.94 / 0 | 5,600.38 / 0 |
| TLS 1.3 64 B | 135,215 | 124,724 | -8.04% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 220,872 | 188,832 | -15.32% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 138,751 | 127,677 | -8.21% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 287,459 | 272,242 | -5.01% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 100.29 | 35.74 | -64.06% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 108.44 | 48.44 | -55.10% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 29.80 | 16.13 | -45.95% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 144,582 | 128,095 | -10.94% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 53.88 | 38.10 | -28.72% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 575 | 472 | -17.85% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 313,449 | 292,130 | -6.79% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 327,587 | 318,405 | -4.17% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 330,653 | 307,413 | -7.72% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 read after zero write | 218,502 | 200,403 | -8.88% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 write after zero write | 223,955 | 209,146 | -5.98% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 flush after zero write | 217,737 | 197,835 | -9.19% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 2 records | 189,185 | 169,331 | -11.55% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 195,297 | 169,025 | -13.28% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 227,694 | 181,417 | -19.93% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 201,789 | 170,071 | -15.31% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 267,039 | 217,538 | -18.56% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 full response | 249,925 | 220,443 | -12.10% | 3 / 0 | 32,792 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 pair response | 171,368 | 151,091 | -10.99% | 3 / 0 | 6,024 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 mixed response | 243,672 | 206,989 | -14.81% | 5 / 0 | 24,601 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16385 B | 227,766 | 194,607 | -14.85% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 432,124 | 381,477 | -11.17% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 472,628 | 416,604 | -11.85% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 559,588 | 474,247 | -15.59% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 158,362 | 149,428 | -5.74% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 137,314 | 128,027 | -6.71% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 157,855 | 148,204 | -6.10% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 135,908 | 127,060 | -7.16% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 1,969,601 | 2,915 | -99.85% | 32 / 1 | 14,960 / 1,216 | 7.56 / 0 | 2,784.94 / 0 |
| Open and send | 2,063,451 | 282,112 | -86.29% | 33 / 3 | 19,056 / 7,360 | 7.47 / 0 | 2,775.44 / 0 |
| TLS 1.2 flight read | 10,703,314 | 2,847,903 | -73.49% | 90 / 5 | 26,850.94 / 10,048 | 20.56 / 1 | 19,593.94 / 4,096 |
| TLS 1.2 flight send | 10,563,520 | 2,838,712 | -73.20% | 90 / 5 | 26,818.88 / 10,016 | 13.62 / 0 | 3,208.38 / 0 |
| TLS 1.2 first write | 10,847,772 | 2,902,009 | -72.97% | 92 / 7 | 26,932.62 / 15,911 | 15.66 / 0 | 7,311.62 / 0 |
| TLS 1.2 first read | 10,637,052 | 2,859,866 | -73.48% | 90 / 5 | 26,835.31 / 15,880 | 15.62 / 0 | 7,310.19 / 0 |
| TLS 1.2 paused | 10,883,908 | 2,867,822 | -73.44% | 90 / 5 | 26,834.94 / 15,880 | 15.47 / 0 | 7,284.69 / 0 |
| TLS 1.2 send | 13,765,860 | 4,722,405 | -66.77% | 90 / 5 | 26,818.69 / 15,864 | 13.5 / 0 | 3,198.25 / 0 |
| TLS 1.2 renew flight read | 3,842,622 | 1,744,421 | -55.36% | 72 / 5 | 24,140 / 10,208 | 18 / 1 | 23,418.75 / 4,096 |
| TLS 1.2 renew flight send | 3,515,594 | 1,682,220 | -53.30% | 72 / 5 | 24,108 / 10,176 | 8.81 / 0 | 2,914 / 0 |
| TLS 1.3 first write | 4,681,084 | 2,339,596 | -50.53% | 118 / 7 | 31,344.94 / 16,737 | 10.59 / 0 | 6,923.19 / 0 |
| TLS 1.3 first read | 4,664,677 | 2,315,121 | -50.33% | 116 / 5 | 31,248.16 / 16,706 | 10.66 / 0 | 6,930.5 / 0 |
| TLS 1.3 paused | 4,724,573 | 2,376,444 | -49.49% | 116 / 5 | 31,247.94 / 16,706 | 10.66 / 0 | 6,942.25 / 0 |
| TLS 1.3 protected read | 4,788,283 | 2,396,090 | -49.83% | 116 / 5 | 31,264.31 / 9,850 | 14.47 / 0 | 15,102.62 / 0 |
| TLS 1.3 finished send | 4,818,903 | 2,537,365 | -47.05% | 116 / 5 | 31,231.94 / 9,818 | 8.38 / 0 | 2,806.56 / 0 |
| TLS 1.3 blocked send | 4,854,983 | 2,580,524 | -46.37% | 116 / 5 | 31,232 / 9,818 | 8.5 / 0 | 2,813 / 0 |
| TLS 1.3 send | 4,854,434 | 2,664,400 | -45.25% | 116 / 5 | 31,232.03 / 16,690 | 8.62 / 0 | 2,834.38 / 0 |
| TLS 1.3 retry send | 5,058,185 | 2,513,741 | -50.18% | 114 / 7 | 30,375.88 / 18,296 | 17.56 / 0 | 3,547.81 / 0 |

## Scope

Rustls remains the production default. These comparisons cover established streams and the listed response layouts. They do not establish parity for arbitrary provider settings or every ordering of application data, pending output and shutdown.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
cargo check --locked --offline --bin deadsync --no-default-features --features native-tls --target-dir target/native-tls
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
```
