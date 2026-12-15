# TLS reads after a transport error

The first comparison failed after a connection reset. Rustls 0.23.49 returned the next operating system error unchanged. The native stream had entered its failed state, so the caller lost the error code. It also replaced a transport's explicit UnexpectedEof error with a TLS shutdown message.

The [record reader](../../crates/deadlib-net/src/tls/client/wire.rs) now distinguishes an error from the underlying reader, a zero-byte read and a TLS processing error. The [stream](../../crates/deadlib-net/src/tls/client/stream.rs) returns the original transport error and preserves the partial record. A zero-byte read without a close notification produces the same UnexpectedEof message as Rustls for each nonempty read. An empty read still returns zero. TLS processing failures retain their usual alert and failure handling.

## Checks

The [loopback comparison](../../tools/tls-reference/empty_io.rs) injects six errors before a record or after 1, 3, 5, 6 or 12 bytes. It checks the error kind and message, the transport call count, a second error with a specific OS code and the entire decrypted reply on retry. Another case repeats EOF twice before a new request and reply. The P-256 and RSA fixtures each passed 37 scenarios per protocol version for TLS 1.2 and TLS 1.3.

[Native tests](../../crates/deadlib-net/src/tls/client/tests.rs) repeat the error sequence at every incomplete offset of a TLS 1.2 record and distinguish a transport's InvalidData error from a subsequent TLS decoding failure. The scripted reader can resume after EOF or a reset. A real TCP connection may stay disconnected. The client leaves retry decisions to the caller.

## Optimizing the first read

The first release build took roughly 70 cycles to report an immediate connection reset, compared with 55 for Rustls. The stream now attempts the first read directly when the input buffer is empty and has room for a record header. Partial records, pending protocol messages and buffer compaction continue through the record reader. Both paths use the same transport read routine and retry interruptions.

## Windows x64 release results

The native client used fewer cycles in 53 of 55 workloads and tied in 2. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

The connection reset and repeated EOF measurements each run 4,096 calls per timed batch on an established connection with scripted reads. The retry case measures a loopback request and response, including a reset after the first six bytes of the reply record and a successful retry. The other rows repeat the [empty I/O, write, application and handshake comparisons](2026-12-14-tls-empty-io.md).

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,596,308 | 2,708,740 | -74.50% | 90 / 4 | 26,819.38 / 7,744 | 13.56 / 0 | 3,210.06 / 0 |
| TLS 1.2 resumed | 3,339,198 | 1,465,327 | -56.38% | 69 / 4 | 22,900 / 7,744 | 8.5 / 0 | 2,789.75 / 0 |
| TLS 1.2 64 B | 140,456 | 126,504 | -9.12% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 232,330 | 183,756 | -20.78% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 140,617 | 128,967 | -8.77% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 263,232 | 226,466 | -14.66% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 98.28 | 38.10 | -61.21% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 115.19 | 38.16 | -65.68% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 30.06 | 12.22 | -59.43% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 151,582 | 134,433 | -10.48% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 52.30 | 40.46 | -23.78% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 615 | 487 | -19.49% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 16385 B | 224,432 | 189,387 | -15.21% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 442,498 | 373,747 | -14.51% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 493,676 | 424,444 | -14.54% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,792,097 | 2,233,138 | -53.23% | 116 / 4 | 31,231.94 / 8,570 | 8.41 / 0 | 2,815 / 0 |
| TLS 1.3 resumed | 2,687,997 | 1,776,798 | -33.94% | 124 / 4 | 30,608 / 8,608 | 15.25 / 0 | 5,644.25 / 0 |
| TLS 1.3 64 B | 142,480 | 131,247 | -8.59% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 230,626 | 191,503 | -17.29% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 140,250 | 128,706 | -7.27% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 296,764 | 226,651 | -23.59% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 98.50 | 38.16 | -60.67% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 117.06 | 38.91 | -66.58% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 30.06 | 12.16 | -59.50% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 151,541 | 135,342 | -10.52% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 52.30 | 40.46 | -23.96% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 606 | 497 | -19.10% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 16385 B | 232,108 | 194,745 | -15.20% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 445,194 | 386,968 | -13.79% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 498,382 | 432,178 | -12.98% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 582,694 | 502,600 | -14.30% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 164,035 | 155,320 | -5.70% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 141,879 | 131,138 | -7.38% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 160,451 | 151,585 | -5.75% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 143,591 | 132,310 | -8.97% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 2,034,401 | 2,809 | -99.86% | 32 / 1 | 14,960 / 1,216 | 7.66 / 0 | 2,797 / 0 |
| Open and send | 2,037,694 | 276,968 | -86.48% | 33 / 3 | 19,056 / 7,360 | 7.56 / 0 | 2,794.56 / 0 |
| TLS 1.2 flight read | 10,797,370 | 2,740,402 | -74.67% | 90 / 5 | 26,851.12 / 10,032 | 20.53 / 0 | 19,577.88 / 0 |
| TLS 1.2 flight send | 10,610,822 | 2,757,524 | -73.98% | 90 / 5 | 26,819.19 / 10,000 | 13.41 / 0 | 3,194.81 / 0 |
| TLS 1.2 first write | 10,727,926 | 2,742,653 | -74.43% | 92 / 7 | 26,932 / 15,895 | 15.47 / 0 | 7,286.19 / 0 |
| TLS 1.2 first read | 10,530,265 | 2,769,075 | -74.01% | 90 / 5 | 26,834.88 / 15,864 | 15.47 / 0 | 7,304.5 / 0 |
| TLS 1.2 paused | 10,811,967 | 2,788,418 | -74.25% | 90 / 5 | 26,835.19 / 15,864 | 15.44 / 0 | 7,287.62 / 0 |
| TLS 1.2 send | 10,860,394 | 2,817,776 | -74.07% | 90 / 5 | 26,819 / 15,848 | 13.34 / 0 | 3,179.12 / 0 |
| TLS 1.2 renew flight read | 3,415,584 | 1,512,766 | -55.32% | 72 / 5 | 24,140 / 10,192 | 18.12 / 0 | 23,451.12 / 0 |
| TLS 1.2 renew flight send | 3,361,204 | 1,514,687 | -55.08% | 72 / 5 | 24,108 / 10,160 | 8.97 / 0 | 2,927.44 / 0 |
| TLS 1.3 first write | 4,802,468 | 2,317,481 | -51.75% | 118 / 7 | 31,345.16 / 16,721 | 10.5 / 0 | 6,929.44 / 0 |
| TLS 1.3 first read | 4,803,072 | 2,299,976 | -51.86% | 116 / 5 | 31,248.28 / 16,690 | 10.62 / 0 | 6,934.25 / 0 |
| TLS 1.3 paused | 4,853,584 | 2,352,135 | -51.54% | 116 / 5 | 31,248.06 / 16,690 | 10.34 / 0 | 6,901.12 / 0 |
| TLS 1.3 protected read | 4,963,252 | 2,395,376 | -52.28% | 116 / 5 | 31,264 / 9,834 | 14.44 / 0 | 15,110.12 / 0 |
| TLS 1.3 finished send | 4,866,562 | 2,420,317 | -50.32% | 116 / 5 | 31,231.97 / 9,802 | 8.47 / 0 | 2,822.75 / 0 |
| TLS 1.3 blocked send | 4,864,504 | 2,436,313 | -49.88% | 116 / 5 | 31,232 / 9,802 | 8.56 / 0 | 2,835.06 / 0 |
| TLS 1.3 send | 4,846,478 | 2,489,267 | -49.07% | 116 / 5 | 31,232.12 / 16,674 | 8.62 / 0 | 2,844.56 / 0 |
| TLS 1.3 retry send | 5,023,147 | 2,420,810 | -51.30% | 114 / 7 | 30,376.03 / 18,280 | 17.62 / 0 | 3,548.56 / 0 |

## Scope

Rustls remains the production default. These checks cover established streams and the listed error sequences. They do not establish parity for arbitrary provider settings or every ordering of application data, pending output and shutdown.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
cargo check --locked --offline --bin deadsync --no-default-features --features native-tls --target-dir target/native-tls
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
```
