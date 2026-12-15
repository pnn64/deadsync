# TLS 1.3 tickets and resumption

This report describes the earlier client. The [compatibility update](2026-12-14-tls-compatibility.md) supersedes the earlier behavior for repeated groups and zero-lifetime tickets.

The [native client](../../crates/deadlib-net/src/tls/client/mod.rs) keeps the eight newest TLS 1.3 tickets per host and consumes the most recent one when opening a connection. An expired ticket triggers a full handshake. Identities up to 32 bytes fit in the cache entry. For larger opaque tickets the client can reuse the evicted entry's buffer when their lengths match. This avoids retaining a large allocation when a smaller identity arrives.

The [ticket parser](../../crates/deadlib-net/src/tls/client/parse.rs) borrows fields from the authenticated handshake. It avoids initializing the 8 KiB extension bitmap unless the ticket contains multiple extensions. It reports the same I/O errors and sends the same encrypted alerts as Rustls for the tested malformed fields.

## Compatibility and ticket lifetime

[RFC 8446 section 4.6.1](https://www.rfc-editor.org/rfc/rfc8446.html#section-4.6.1) indicates that clients should discard zero-lifetime tickets and requires a seven-day maximum. The pinned Rustls 0.23.49 client offered a zero-lifetime ticket on its next connection. The native candidate follows that observed behavior for compatibility, with an explicit seven-day ceiling even for zero. Rustls treats zero as having no explicit expiry. This is a known difference after seven days. The native client never sends early application data.

The [comparison suite](../../tools/tls-reference/tickets.rs) ran with both RSA and ECDSA certificates. Each run compared 60 cases covering truncated fields, duplicate and unknown extensions, early-data lengths, empty and variable-size identities, and fragmentation at every split in a sample ticket. The loopback peer authenticated the response alerts. Separate checks inspected the next ClientHello for four ticket lifetimes and four batches of twelve identities. Both clients offered the most recent eight in reverse arrival order, once each, including after a failed connection attempt. Tests also cover expiration boundaries, age wraparound, extension bitmap boundaries and buffer reuse.

## Performance

The [release benchmark](../../tools/tls-reference/bench.rs) used a Windows x64 host with an Intel Xeon E5-2696 v4, Rustls 0.23.49 with AWS-LC, optimization level 3, fat LTO and one codegen unit. The loopback ECDSA server ran on another thread. Timings show median client-thread cycles per operation and the median paired ratio minus one across 96 alternating pairs. Each timed batch included four connections with a one-byte round trip or 32 round trips over an established connection.

The ticket workloads timed resumed connections including processing the next tickets. The server checked that each connection after priming actually resumed. One and twelve stateful tickets exercise replacement and eviction. Four encrypted stateless tickets exercise the larger identity path. The default resumed TLS 1.3 case used 5 allocations and 8,705 bytes per connection, compared with 7 allocations and 8,769 bytes in the [previous native run](2026-12-13-tls-rejections.md). The timing comparison below uses the paired Rustls reference.

Heap columns show **Rustls / native**. A separate instrumented build used 32 operations per batch and eight connections during cache fill. Counts, allocation bytes and positive reallocation growth are per operation. Net live and peak bytes cover the batch. The fill measurements start after both clients have established their first connection and allocated their cache.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,493,828 | 2,801,643 | -73.41% |
| TLS 1.2 resumed | 3,327,346 | 1,539,271 | -54.03% |
| TLS 1.2 64 B | 135,627 | 126,130 | -7.64% |
| TLS 1.2 16 KiB | 224,343 | 173,662 | -22.84% |
| TLS 1.3 full | 4,712,830 | 2,292,979 | -51.43% |
| TLS 1.3 resumed | 2,727,808 | 1,817,652 | -33.80% |
| TLS 1.3 64 B | 137,081 | 125,506 | -8.17% |
| TLS 1.3 16 KiB | 221,716 | 181,876 | -18.27% |
| One stateful ticket | 2,809,463 | 1,902,571 | -31.99% |
| Twelve stateful tickets | 3,132,155 | 1,944,715 | -37.73% |
| Four stateless tickets | 2,912,326 | 1,909,732 | -34.22% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,821.31 / 7,760 | 13.59 / 0 | 3,211.62 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,902 / 7,760 | 8.88 / 0 | 2,820 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,902 / 7,760 | 8.62 / 0 | 2,799.19 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.3 full | 116 / 5 | 31,235.19 / 8,667 | 8.5 / 0 | 2,827.94 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 5 | 30,611 / 8,705 | 15 / 0 | 5,617 / 0 | 3,762 / 0 | 17,239 / 7,392 |
| TLS 1.3 resumed | 124 / 5 | 30,611 / 8,705 | 15.06 / 0 | 5,598.75 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| One stateful ticket, fill | 113 / 5 | 29,846 / 8,705 | 14.75 / 0 | 5,531.5 / 0 | 0 / 0 | 13,477 / 7,392 |
| One stateful ticket | 113 / 5 | 29,846 / 8,705 | 15.31 / 0 | 5,650.5 / 0 | 0 / 0 | 13,477 / 7,392 |
| Twelve stateful tickets, fill | 234 / 5 | 38,261 / 8,705 | 15.75 / 0 | 5,693 / 0 | 0 / 0 | 13,477 / 7,392 |
| Twelve stateful tickets | 234 / 5 | 38,261 / 8,705 | 14.88 / 0 | 5,611.38 / 0 | 0 / 0 | 13,477 / 7,392 |
| Four stateless tickets, fill | 146 / 6.5 | 33,165 / 9,201 | 15 / 0 | 5,589.5 / 0 | 3,020 / 640 | 16,625 / 8,160 |
| Four stateless tickets | 146 / 6 | 33,165 / 9,121 | 15.12 / 0 | 5,603.12 / 0 | 0 / 0 | 13,605 / 7,520 |

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --tickets --pairs 96
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::client::
}
```

The Windows 7 x86 and x64 test binaries ran on the Windows development host. Native Windows 7 behavior and timing remain unverified. The [application](2026-12-13-tls-application.md) still defaults to Rustls. Broader interoperability testing and independent cryptographic review remain open.
