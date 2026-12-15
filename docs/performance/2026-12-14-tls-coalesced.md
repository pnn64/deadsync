# TLS reads spanning adjacent records

With two 32-byte records arriving together and a 1,024-byte destination, Rustls 0.23.49 returned 64 bytes on the first read. The native stream originally needed two reads of 32 bytes each. Both made a single call to the transport.

The [native stream](../../crates/deadlib-net/src/tls/client/stream.rs) now processes the remaining complete records from that transport read before returning plaintext. It packs authenticated application bytes together in the existing receive buffer. The [record reader](../../crates/deadlib-net/src/tls/client/wire.rs) stops before pulling more data from the socket. An incomplete record stays available for the next read. An intervening TLS 1.3 key update takes effect before the next write, and a clean shutdown returns EOF only after the buffered bytes have been delivered.

## Checks

The [loopback test](../../tools/tls-reference/coalesced.rs) groups 2, 3, 8 or 32 records. The socket supplies either all records or a final partial record of 1, 4, 5, 6 or 24 bytes. Destination sizes are 0, 1, 31, 32, 33 and 1,024 bytes. The comparison checks the first two read lengths, the transport call count, the next write's ciphertext length and the full reply. It also checks a close notification following two records. TLS 1.3 adds a key update between the first two records of each complete group. Both P-256 and RSA fixtures passed 145 cases for TLS 1.2 and 169 cases for TLS 1.3.

The same test verifies that vectored writes on the owned stream accept only the first nonempty slice. Both clients already matched. The [native tests](../../crates/deadlib-net/src/tls/client/tests.rs) check every incomplete prefix of a trailing record, data buffered before a clean close and a fragmented 64,000-byte ticket following an application record.

## Windows x64 release results

The native client used fewer cycles in 68 of 70 workloads and tied in 2. None increased the number of Rust allocations, allocated bytes, reallocations or growth.

Each new benchmark measures a request, a group of 32-byte application records and an acknowledgment. The short-read and key-update cases start with a one-byte destination and consume the remaining bytes after sending the acknowledgment. Each timed batch uses 32 exchanges. The other workloads repeat the [duplex, application and handshake comparisons](2026-12-14-tls-duplex.md).

Cycle columns show median client-thread cycles per operation over 48 alternating pairs with a P-256 peer. Change is the median paired ratio minus one. Both binaries use optimization level 3, fat LTO and one codegen unit. Each heap cell shows Rustls / native per operation from a separate instrumented build. Counts cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth sums positive reallocation deltas.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 10,613,017 | 2,779,775 | -73.94% | 90 / 4 | 26,821.12 / 7,744 | 13.41 / 0 | 3,187.12 / 0 |
| TLS 1.2 resumed | 3,249,917 | 1,424,280 | -55.65% | 69 / 4 | 22,902 / 7,744 | 8.56 / 0 | 2,802.19 / 0 |
| TLS 1.2 64 B | 138,124 | 127,379 | -8.18% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16384 B | 233,791 | 182,254 | -21.62% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 retry 64 B | 139,767 | 125,482 | -9.90% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 retry 32769 B | 264,504 | 220,574 | -16.35% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty read (blocked) | 100.37 | 34.56 | -65.01% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty write (blocked) | 111.17 | 45.98 | -57.76% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 empty buffered write | 30.65 | 16.34 | -45.14% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 read retry after 6 B | 148,629 | 132,568 | -10.71% | 2 / 0 | 32 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 connection reset | 53.08 | 38.91 | -27.63% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 repeated EOF | 605 | 493 | -18.02% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex read | 319,582 | 289,157 | -10.04% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex write | 323,714 | 284,722 | -12.30% | 5 / 0 | 93 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 duplex flush | 327,498 | 293,976 | -9.76% | 5 / 0 | 93 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.2 coalesced 2 records | 177,377 | 159,419 | -10.68% | 4 / 0 | 124 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 8 records | 185,402 | 162,042 | -12.33% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 coalesced 32 records | 216,760 | 168,792 | -22.21% | 34 / 0 | 1,084 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 8 records, short read | 189,631 | 162,259 | -15.20% | 10 / 0 | 316 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16385 B | 233,082 | 187,703 | -19.63% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65536 B | 456,244 | 379,845 | -16.76% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 65537 B | 496,475 | 406,034 | -17.78% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,635,840 | 2,156,505 | -53.49% | 116 / 4 | 31,235.19 / 8,570 | 8.47 / 0 | 2,824.25 / 0 |
| TLS 1.3 resumed | 2,604,944 | 1,667,487 | -36.55% | 124 / 4 | 30,611 / 8,608 | 14.75 / 0 | 5,562.12 / 0 |
| TLS 1.3 64 B | 135,750 | 124,378 | -8.72% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16384 B | 227,663 | 177,383 | -21.62% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 retry 64 B | 136,824 | 125,551 | -8.51% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 retry 32769 B | 287,346 | 219,997 | -23.83% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty read (blocked) | 105.73 | 35.80 | -65.80% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty write (blocked) | 115.30 | 47.75 | -58.56% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered read | 4.29 | 4.29 | 0.00% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 empty buffered write | 31.46 | 16.93 | -45.12% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 read retry after 6 B | 146,880 | 127,903 | -12.52% | 2 / 0 | 25 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 connection reset | 53.11 | 38.18 | -28.08% | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 repeated EOF | 591 | 490 | -17.25% | 3 / 3 | 200 / 200 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex read | 317,531 | 285,134 | -10.12% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex write | 318,961 | 272,619 | -15.10% | 5 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 duplex flush | 318,604 | 290,258 | -8.27% | 5 / 0 | 72 / 0 | 2 / 0 | 4,096 / 0 |
| TLS 1.3 coalesced 2 records | 182,524 | 162,379 | -11.65% | 4 / 0 | 110 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 8 records | 193,253 | 166,055 | -13.69% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 coalesced 32 records | 218,807 | 174,602 | -20.35% | 34 / 0 | 1,070 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, short read | 197,337 | 166,343 | -15.51% | 10 / 0 | 302 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 8 records, KeyUpdate | 260,330 | 188,406 | -27.65% | 23 / 0 | 793 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16385 B | 221,462 | 180,120 | -18.25% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65536 B | 443,349 | 361,043 | -19.02% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 65537 B | 495,079 | 419,207 | -14.99% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 KeyUpdate 65,536 B | 584,899 | 491,217 | -16.22% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 HTTPS | 162,128 | 151,160 | -6.73% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 137,578 | 126,429 | -8.46% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 160,828 | 150,124 | -6.55% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 138,038 | 124,655 | -9.38% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| Open and drop | 2,040,544 | 2,943 | -99.86% | 32 / 1 | 14,960 / 1,216 | 7.38 / 0 | 2,769.88 / 0 |
| Open and send | 2,032,910 | 278,748 | -86.29% | 33 / 3 | 19,056 / 7,360 | 7.56 / 0 | 2,801.19 / 0 |
| TLS 1.2 flight read | 10,663,585 | 2,793,110 | -73.79% | 90 / 5 | 26,852.69 / 10,032 | 20.56 / 0 | 19,595.56 / 0 |
| TLS 1.2 flight send | 10,553,203 | 2,800,793 | -73.49% | 90 / 5 | 26,821.06 / 10,000 | 13.41 / 0 | 3,194.44 / 0 |
| TLS 1.2 first write | 10,762,387 | 2,818,572 | -73.78% | 92 / 7 | 26,934.12 / 15,895 | 15.59 / 0 | 7,301.5 / 0 |
| TLS 1.2 first read | 10,700,625 | 2,819,450 | -73.68% | 90 / 5 | 26,837.12 / 15,864 | 15.5 / 0 | 7,282.12 / 0 |
| TLS 1.2 paused | 10,735,114 | 2,810,560 | -73.93% | 90 / 5 | 26,837.12 / 15,864 | 15.53 / 0 | 7,297.38 / 0 |
| TLS 1.2 send | 10,766,749 | 2,852,622 | -73.43% | 90 / 5 | 26,820.69 / 15,848 | 13.56 / 0 | 3,207.12 / 0 |
| TLS 1.2 renew flight read | 3,388,285 | 1,568,684 | -54.16% | 72 / 5 | 24,142 / 10,192 | 18.03 / 0 | 23,415.06 / 0 |
| TLS 1.2 renew flight send | 3,385,459 | 1,591,567 | -53.19% | 72 / 5 | 24,110 / 10,160 | 9 / 0 | 2,928.88 / 0 |
| TLS 1.3 first write | 4,695,187 | 2,341,791 | -50.12% | 118 / 7 | 31,348.12 / 16,721 | 10.53 / 0 | 6,928.75 / 0 |
| TLS 1.3 first read | 4,680,618 | 2,356,826 | -49.63% | 116 / 5 | 31,251.22 / 16,690 | 10.56 / 0 | 6,928.19 / 0 |
| TLS 1.3 paused | 4,785,402 | 2,389,148 | -49.85% | 116 / 5 | 31,250.88 / 16,690 | 10.66 / 0 | 6,933.62 / 0 |
| TLS 1.3 protected read | 5,022,709 | 2,514,976 | -50.31% | 116 / 5 | 31,267.16 / 9,834 | 14.41 / 0 | 15,104.5 / 0 |
| TLS 1.3 finished send | 4,741,392 | 2,457,906 | -48.23% | 116 / 5 | 31,235.12 / 9,802 | 8.44 / 0 | 2,814 / 0 |
| TLS 1.3 blocked send | 4,718,592 | 2,494,151 | -47.73% | 116 / 5 | 31,234.72 / 9,802 | 8.56 / 0 | 2,832.44 / 0 |
| TLS 1.3 send | 4,749,267 | 2,537,447 | -46.37% | 116 / 5 | 31,235.09 / 16,674 | 8.47 / 0 | 2,826.56 / 0 |
| TLS 1.3 retry send | 4,941,357 | 2,449,456 | -50.67% | 114 / 7 | 30,376.88 / 18,280 | 17.53 / 0 | 3,546.06 / 0 |

The release comparisons used a fixed-size chunk iterator to verify the reply. A subsequent Clippy cleanup switched this assertion to array slices. The TLS implementation and the measured exchanges were unchanged.

## Scope

Rustls remains the production default. These checks cover established streams and the listed error sequences. They do not establish parity for arbitrary provider settings or every ordering of application data, pending output and shutdown.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
cargo check --locked --offline --bin deadsync --no-default-features --features native-tls --target-dir target/native-tls
py tools/tls-reference/run.py --require-candidate --writes --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
```
