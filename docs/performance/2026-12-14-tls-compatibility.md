# TLS 1.3 compatibility with Rustls 0.23.49

Standard DeadSync builds still use Rustls. The opt-in native client now matches two behaviors of the pinned version that differ from RFC 8446. The results below cover the specified cases only.

## Retry with a cookie

The [native parser](../../crates/deadlib-net/src/tls/hello/server.rs) accepts a request for an already offered group only when the server also supplies a valid cookie. In that case the client generates a fresh key share for the requested group. A repeated group without a cookie still fails. A cookie alone preserves the original shares. [RFC 8446 section 4.2.8](https://www.rfc-editor.org/rfc/rfc8446.html#section-4.2.8) requires rejecting an already offered group even with a cookie.

The [scripted comparison](../../tools/tls-reference/keyshare13/retry.rs) passed 126 cases. The 20 new cases cover P-384 and X25519MLKEM768 with five cookie lengths and two read limits. They check cookie bytes, the single replacement share, its length and freshness, the preserved ClientHello fields and the eventual error and alert. The peer ends the exchange after the second ClientHello.

## Ticket expiry

The [native parser](../../crates/deadlib-net/src/tls/client/parse.rs) preserves the pinned client's zero lifetime sentinel. The [ticket cache](../../crates/deadlib-net/src/tls/client/mod.rs) applies no explicit expiry to those tickets. They remain subject to eviction and single use. Nonzero lifetimes are capped at seven days. [RFC 8446 section 4.6.1](https://www.rfc-editor.org/rfc/rfc8446.html#section-4.6.1) says to discard zero-lifetime tickets immediately and forbids caching any ticket beyond seven days.

The [reference fixture](../../tools/tls-reference/tickets.rs) now inspects the next ClientHello from both clients using [controlled client time](2026-12-15-tls-client-clock.md). The [native unit test](../../crates/deadlib-net/src/tls/client/tests.rs) supplies the same six times to the parser, cache and offer code. Both use a ticket age offset of seven. Elapsed milliseconds saturate at the maximum unsigned 32-bit value before the offset is added with wrapping arithmetic.

| Lifetime in seconds | Elapsed seconds | Offered age including offset |
| ---: | ---: | ---: |
| 0 | 604,801 | 604,801,007 |
| 0 | 4,294,968 | 6 |
| 60 | 60 | 60,007 |
| 60 | 61 | No offer |
| 4,294,967,295 | 604,800 | 604,800,007 |
| 4,294,967,295 | 604,801 | No offer |

## Release measurements

Windows x64, opt-level 3, fat LTO, one codegen unit. Each timing is the median client-thread cycle count per operation across 48 alternating pairs. Change is the median paired ratio minus one. The retry cases measure the initial handshake through the scripted rejection. The ticket cases measure resumed connections processing fresh tickets. The fixed-clock boundary checks above are correctness tests.

Heap counts come from a separate instrumented build using the same release libraries. Each heap cell shows Rustls / native per operation. Bytes measure initial allocations. Growth sums positive reallocation deltas. The counters exclude internal C allocations and stack storage.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Cookie only | 1,866,162 | 250,312 | -86.66% | 60 / 6 | 25,935 / 8,776 | 18.84 / 0 | 7,633.38 / 0 |
| 32 KiB cookie | 2,452,144 | 297,642 | -88.11% | 62 / 6 | 156,537 / 73,896 | 23.75 / 1 | 196,323.31 / 12,317 |
| X25519 | 2,036,411 | 292,511 | -85.56% | 61 / 6 | 22,300 / 8,776 | 17.56 / 0 | 4,055.69 / 0 |
| P-256 | 1,911,708 | 322,253 | -84.31% | 61 / 6 | 22,399 / 8,776 | 17.53 / 0 | 4,061.44 / 0 |
| P-384 again | 3,382,468 | 374,933 | -88.95% | 61 / 6 | 22,495 / 8,776 | 17.38 / 0 | 4,078.44 / 0 |
| Hybrid group again | 2,224,221 | 358,718 | -83.81% | 68 / 6 | 30,772 / 8,776 | 18.34 / 0 | 7,308.75 / 0 |
| Empty cookie | 1,877,082 | 252,370 | -86.60% | 38 / 5 | 19,179 / 6,608 | 7.62 / 0 | 2,794.50 / 0 |
| Changed suite | 1,899,032 | 253,111 | -86.66% | 64 / 7 | 26,218 / 9,160 | 17.97 / 0 | 7,495.12 / 0 |
| One ticket | 2,726,876 | 1,827,887 | -33.53% | 113 / 4 | 29,844 / 8,608 | 15.06 / 0 | 5,620.25 / 0 |
| Twelve tickets | 3,028,634 | 1,810,245 | -39.90% | 234 / 4 | 38,248 / 8,608 | 14.81 / 0 | 5,589.62 / 0 |
| Four stateless tickets | 2,710,139 | 1,826,816 | -33.92% | 146 / 5 | 33,160 / 8,896 | 15 / 0 | 5,604.88 / 0 |

## Remaining work

These tests do not establish complete parity. The [write error comparison](2026-12-14-tls-write-errors.md) covers transport failures. The [buffered write checks](2026-12-14-tls-queued-flight.md) cover interrupted output when plaintext is already queued. The [Finished retry checks](2026-12-14-tls-finished-retries.md) cover sustained stalls after peer authentication. The [handshake zero-write checks](2026-12-14-tls-handshake-zero-writes.md) cover stalled ClientHello and encrypted response writes. The [handshake failure checks](2026-12-14-tls-handshake-failures.md) cover repeated rejections, partial alerts and socket errors during negotiation. The [terminal error checks](2026-12-14-tls-terminal-io.md) cover buffered plaintext and later I/O after an established connection fails. The [response read checks](2026-12-14-tls-read-windows.md) cover successive large and small records on one connection. The [zero-byte write checks](2026-12-14-tls-write-zero.md) cover stalled writes and recovery across record boundaries. The [multi-record comparisons](2026-12-14-tls-coalesced.md) cover several application records arriving together. The [duplex comparisons](2026-12-14-tls-duplex.md) cover replies received while output is blocked. The [read recovery checks](2026-12-14-tls-read-recovery.md) cover socket errors, repeated EOF and retries during a record. The [empty I/O checks](2026-12-14-tls-empty-io.md) cover zero-length reads and writes on established streams. The [deferred handshake tests](2026-12-14-tls-deferred.md) cover first I/O and retries while receiving ServerHello. The [ClientHello write checks](2026-12-14-tls-client-hello-writes.md) cover both hello exchanges. The [protected handshake tests](2026-12-14-tls-protected-io.md) cover TLS 1.3 after ServerHello. The [TLS 1.2 tests](2026-12-14-tls12-io.md) cover interruptions after ServerHello in full and resumed handshakes. The [application I/O tests](2026-12-14-tls-first-io.md) cover reads and writes while the server flight is incomplete. The [initial entropy checks](2026-12-14-tls-open-entropy.md) cover failures during connection creation. The [shared configuration builder](2026-12-14-tls-shared-config.md) works in both builds. The [cipher suite comparison](2026-12-15-tls-cipher-suites.md) covers ordered offers and single-version clients. The [root import and shutdown comparison](2026-12-15-tls-root-import.md) covers local CA diagnostics and peer shutdown with queued output. Callers using Rustls-specific providers or verifiers still require Rustls.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --native-only --require-candidate --retry --pairs 48
py tools/tls-reference/run.py --native-only --require-candidate --tickets --pairs 48
```
