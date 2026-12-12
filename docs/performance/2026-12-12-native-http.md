# Native HTTP client

The baseline is ureq 3.6.0 with the game?s features at `2f2a50974`.
`deadlib-net` handles blocking HTTP/1.1, connection reuse, cookies,
redirects, request deadlines and response limits. The game, workshop and
updater use that client. HTTPS and secure WebSockets share rustls 0.23.48
and webpki-roots 1.0.12. The TLS provider remains AWS-LC.
`deadlib-compress` decodes gzip, including fragmented streams.

## Dependencies

These counts include distinct external package versions on normal Cargo
edges reachable from the game. The isolated reference runner and workspace
crates are excluded. No target gained an external package. Across the
workspace, 16 packages disappeared from Cargo.lock.

| Target | Before | After | Removed |
| --- | ---: | ---: | ---: |
| x86_64-pc-windows-msvc | 109 | 58 | 51 |
| x86_64-unknown-linux-gnu | 163 | 141 | 22 |
| aarch64-apple-darwin | 131 | 80 | 51 |
| x86_64-unknown-freebsd | 163 | 141 | 22 |

## Reproducing the comparison

Run from the repository root with Rust, Python 3, OpenSSL and an offline
Cargo cache for both versions. On Windows the script can use OpenSSL in
WSL Debian. The runner creates a separate project under
`target/http-reference`, copies the previous lockfile and reads the old
client dependency from the baseline commit. It generates a local TLS
certificate for the test agents only. It also checks that the default
trust store rejects this certificate. It clears proxy variables in the
benchmark process so traffic stays on loopback.

```text
python tools/http-reference/run.py --pairs 32
python tools/http-reference/run.py --allocations
```

Use `--baseline` for two instances of the old client. The measured builds
use opt-level 3, LTO and panic abort. The Linux run used WSL Debian with
`taskset -c 6`. Both runs used x86-64. The server and client run on separate
threads. Each pair alternates which client runs first after warm-up.
The harness checks status and data, query and form escaping, a cookie
round trip, ETags, redirects, identity encoding for ranges and decoded
gzip content. The streaming cases read into a 64 KiB buffer.
The range fixture sends 256 KiB. Gzip fixtures expand to 64 KiB.

## Time per request

Each row gives the median of 32 batches per client. Cycle counts cover the
calling thread via QueryThreadCycleTime on Windows and user-space hardware
cycles via perf_event_open on Linux. Elapsed time includes server waits.
Wins count pairs with fewer native cycles. Compare clients within each row.
These are warm loopback requests. The figures exclude initial DNS, TCP and
TLS setup and cannot predict remote service latency or frame rate.

| Host | Operation | Old cycles | Native cycles | Change | Old ?s | Native ?s | Wins |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows | GET | 449,184 | 145,940 | -67.5% | 363.97 | 98.55 | 32/32 |
| Windows | Encoded query | 459,813 | 151,503 | -67.1% | 375.56 | 100.13 | 32/32 |
| Windows | JSON POST | 509,711 | 169,739 | -66.7% | 398.81 | 108.72 | 32/32 |
| Windows | Form POST | 515,846 | 169,126 | -67.2% | 391.77 | 108.31 | 32/32 |
| Windows | Chunked | 446,866 | 148,060 | -66.9% | 368.17 | 97.54 | 32/32 |
| Windows | Gzip buffer | 887,880 | 334,319 | -62.3% | 582.26 | 187.13 | 32/32 |
| Windows | Chunked gzip stream | 599,372 | 255,192 | -57.4% | 462.01 | 146.77 | 32/32 |
| Windows | 256 KiB range | 581,202 | 255,649 | -56.0% | 594.52 | 256.39 | 32/32 |
| Windows | Conditional GET | 464,982 | 148,127 | -68.1% | 386.53 | 98.11 | 32/32 |
| Windows | Redirect | 896,707 | 298,287 | -66.7% | 741.06 | 198.25 | 32/32 |
| Windows | Set cookie | 482,051 | 163,490 | -66.1% | 384.38 | 106.54 | 32/32 |
| Windows | Send cookie | 469,830 | 150,590 | -67.9% | 391.99 | 100.83 | 32/32 |
| Windows | HTTPS GET | 496,351 | 161,657 | -67.4% | 410.43 | 109.13 | 32/32 |
| Linux | GET | 87,290 | 8,392 | -90.4% | 263.53 | 36.88 | 32/32 |
| Linux | Encoded query | 100,950 | 10,742 | -89.4% | 278.84 | 39.69 | 32/32 |
| Linux | JSON POST | 126,289 | 13,954 | -89.0% | 353.26 | 48.22 | 32/32 |
| Linux | Form POST | 102,486 | 11,378 | -88.9% | 298.74 | 41.78 | 32/32 |
| Linux | Chunked | 93,611 | 9,218 | -90.2% | 273.53 | 38.17 | 32/32 |
| Linux | Gzip buffer | 255,279 | 87,430 | -65.8% | 344.19 | 75.06 | 32/32 |
| Linux | Chunked gzip stream | 243,572 | 116,389 | -52.2% | 333.83 | 86.70 | 32/32 |
| Linux | 256 KiB range | 174,838 | 41,241 | -76.4% | 443.43 | 174.77 | 32/32 |
| Linux | Conditional GET | 89,189 | 9,221 | -89.7% | 270.25 | 37.14 | 32/32 |
| Linux | Redirect | 175,847 | 18,170 | -89.7% | 534.80 | 76.06 | 32/32 |
| Linux | Set cookie | 111,201 | 12,539 | -88.7% | 282.57 | 41.87 | 32/32 |
| Linux | Send cookie | 97,053 | 9,289 | -90.4% | 274.92 | 38.19 | 32/32 |
| Linux | HTTPS GET | 114,547 | 18,643 | -83.7% | 289.66 | 53.15 | 32/32 |

## Allocations

Each cell shows the baseline followed by the native result. Calls and bytes
are per request, measured in a separate run with a thread-local counting
allocator. Initial allocation bytes exclude reallocations. Growth sums the
positive size increases on reallocations. Net and peak are byte deltas
across a whole warmed batch on the client thread. Work done on other threads
and native library allocations outside Rust?s global allocator are excluded.
A positive net delta can include deferred frees and does not establish a leak.

| Host | Operation | Allocations | Initial bytes | Reallocations | Growth bytes | Batch net | Batch peak |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows | GET | 45 to 4 | 4,064 to 804 | 7 to 0 | 122 to 0 | 17,664 to 0 | 20,289 to 793 |
| Windows | Encoded query | 51 to 4 | 4,305 to 834 | 16 to 1 | 361 to 96 | 17,664 to 0 | 20,378 to 892 |
| Windows | JSON POST | 49 to 5 | 4,744 to 934 | 8 to 0 | 410 to 0 | 17,664 to 0 | 21,253 to 923 |
| Windows | Form POST | 51 to 6 | 4,754 to 1,076 | 13 to 0 | 454 to 0 | 17,664 to 0 | 21,269 to 1,051 |
| Windows | Chunked | 44 to 4 | 4,072 to 1,052 | 7 to 0 | 121 to 0 | 17,664 to 0 | 20,294 to 796 |
| Windows | Gzip buffer | 49 to 5 | 80,376 to 42,143 | 18 to 2 | 131,130 to 68,736 | 6,624 to 0 | 214,904 to 110,084 |
| Windows | Chunked gzip stream | 47 to 7 | 80,351 to 72,113 | 6 to 0 | 90 to 0 | 6,624 to 0 | 83,832 to 71,316 |
| Windows | 256 KiB range | 48 to 4 | 4,755 to 924 | 6 to 0 | 90 to 0 | 2,208 to 0 | 5,529 to 924 |
| Windows | Conditional GET | 45 to 4 | 4,578 to 930 | 6 to 0 | 90 to 0 | 17,664 to 0 | 20,380 to 930 |
| Windows | Redirect | 86 to 6 | 8,330 to 1,103 | 13 to 0 | 212 to 0 | 17,664 to 0 | 20,959 to 836 |
| Windows | Set cookie | 70 to 7 | 4,392 to 823 | 13 to 0 | 464 to 0 | 8,832 to 0 | 11,795 to 821 |
| Windows | Send cookie | 50 to 4 | 4,137 to 803 | 9 to 0 | 416 to 0 | 13,248 to 0 | 16,179 to 797 |
| Windows | HTTPS GET | 52 to 6 | 4,346 to 1,019 | 9 to 0 | 422 to 0 | 13,248 to 0 | 16,177 to 794 |
| Linux | GET | 45 to 4 | 4,064 to 804 | 7 to 0 | 122 to 0 | 17,664 to 0 | 20,289 to 793 |
| Linux | Encoded query | 51 to 4 | 4,305 to 834 | 16 to 1 | 361 to 96 | 17,664 to 0 | 20,378 to 892 |
| Linux | JSON POST | 48.99 to 5 | 4,743.25 to 934 | 8 to 0 | 410 to 0 | 17,616 to 0 | 21,205 to 923 |
| Linux | Form POST | 51 to 6 | 4,754 to 1,076 | 13 to 0 | 454 to 0 | 17,664 to 0 | 21,269 to 1,051 |
| Linux | Chunked | 43.99 to 4 | 4,071.25 to 1,052 | 7 to 0 | 121 to 0 | 17,664 to 0 | 20,294 to 796 |
| Linux | Gzip buffer | 49 to 5 | 80,376 to 42,143 | 18 to 2 | 131,130 to 68,736 | 6,624 to 0 | 214,904 to 110,084 |
| Linux | Chunked gzip stream | 47 to 7 | 80,351 to 72,113 | 6 to 0 | 90 to 0 | 6,624 to 0 | 83,832 to 71,316 |
| Linux | 256 KiB range | 48 to 4 | 4,755 to 924 | 6 to 0 | 90 to 0 | 2,208 to 0 | 5,529 to 924 |
| Linux | Conditional GET | 45 to 4 | 4,578 to 930 | 6 to 0 | 90 to 0 | 17,664 to 0 | 20,380 to 930 |
| Linux | Redirect | 85.97 to 6 | 8,327 to 1,103 | 13 to 0 | 212 to 0 | 17,568 to 0 | 20,863 to 836 |
| Linux | Set cookie | 70 to 7 | 4,392 to 823 | 13 to 0 | 464 to 0 | 8,832 to 0 | 11,795 to 821 |
| Linux | Send cookie | 50 to 4 | 4,137 to 803 | 9 to 0 | 416 to 0 | 13,248 to 0 | 16,179 to 797 |
| Linux | HTTPS GET | 52 to 6 | 4,346 to 1,019 | 9 to 0 | 422 to 0 | 13,248 to 0 | 16,177 to 794 |

The first chunked gzip comparison exposed a connection reuse bug. A gzip
member could finish before the HTTP reader processed the final zero chunk.
The reader now consumes that terminator and any trailers before returning
the connection to the pool. A regression test waits for the next request
on the same socket.
