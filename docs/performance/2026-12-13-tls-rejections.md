# Rejecting damaged TLS records

The native [record reader](../../crates/deadlib-net/src/tls/client/wire.rs) now checks the type, version and length as those fields arrive. It uses the alert and I/O error observed with Rustls 0.23.49 for the cases below. A failed authentication terminates the stream. Subsequent reads cannot deliver data from that record or its suffix, and writes cannot resume. The original typed decryption error remains available to TLS 1.2 session eviction.

## Bounds and alerts

The [cipher layer](../../crates/deadlib-net/src/tls/record/mod.rs) authenticates a bounded ciphertext before classifying its plaintext length. A bad tag gets a fatal bad_record_mac alert. An authenticated record with excessive plaintext gets record_overflow. See [RFC 8446 section 5.2](https://www.rfc-editor.org/rfc/rfc8446.html#section-5.2) and [RFC 5246 section 6.2.3](https://www.rfc-editor.org/rfc/rfc5246.html#section-6.2.3).

The outer reader rejects payload lengths at or above 18,432 bytes before allocating the body, matching the pinned Rustls deframer. That bound only controls how much input can reach authentication. The application limit is still 16,384 bytes. A maximum valid record still fits the previous receive buffer. Longer inputs can grow it to at most 18,436 bytes including the header. Extending the software and accelerated x64 AES counter tables costs 1,280 extra static bytes on builds using both tables. These tables are shared across connections.

## Checks

The [comparison harness](../../tools/tls-reference/alerts.rs) ran 14 new cases before ServerHello, 14 on established TLS 1.2 connections and 17 on established TLS 1.3 connections. Each ran with RSA and ECDSA fixtures, giving 90 new comparisons. They cover partial headers, bad versions and content types, ChangeCipherSpec sequencing, short or changed tags, corrupted ciphertext, size limits, consecutive empty records, TLS 1.3 padding and protected ChangeCipherSpec. A local ChaCha20-Poly1305 peer decrypts replies. The client checks error kind and message, output bytes and EOF where applicable.

The largest authenticated and damaged inputs are unit tested with AES-128-GCM, AES-256-GCM and ChaCha20-Poly1305. The forced software AES tests also compare output with the default path across the extra counter groups. The separate [record suite](../../tools/tls-reference/records.rs) checks encryption, modified ciphertext, replay and loopback exchange under both versions. The Windows 7 x86 and x64 test binaries ran on the Windows development host. Native Windows 7 runtime behavior and performance remain unverified.

## Performance

The Windows x64 host used an Intel Xeon E5-2696 v4, Rustls 0.23.49 with AWS-LC, release optimization level 3, fat LTO and one codegen unit. Each timing reports median client-thread cycles per operation and the median paired ratio minus one across 96 alternating pairs. A local ECDSA server ran on another thread.

The [bad-tag workload](../../tools/tls-reference/bench.rs) includes TCP setup, a full handshake, a one-byte request, rejection of the first damaged AES-GCM application record, sending the encrypted alert and formatting the error. The peer checks the decrypted alert. The resulting difference includes handshake costs and cannot isolate authentication speed. Each timed batch uses four connections or 32 round trips on an established connection.

Heap columns show **Rustls / native**. A separate instrumented build measures four rejected connections, eight connections during session cache fill and 32 operations for the other rows. Allocation counts, allocation bytes and positive reallocation growth are per operation. Net live and peak bytes cover the batch.

| Client operation | Rustls cycles | Native cycles | Paired change |
| --- | ---: | ---: | ---: |
| TLS 1.2 full | 10,489,466 | 2,737,632 | -73.90% |
| TLS 1.2 resumed | 3,298,646 | 1,491,612 | -54.63% |
| TLS 1.2 64 B | 133,600 | 124,347 | -6.83% |
| TLS 1.2 16 KiB | 225,351 | 174,609 | -22.34% |
| TLS 1.2 bad tag | 10,759,835 | 2,975,844 | -72.33% |
| TLS 1.3 full | 4,765,565 | 2,384,181 | -50.15% |
| TLS 1.3 resumed | 2,806,006 | 1,931,326 | -33.60% |
| TLS 1.3 64 B | 136,388 | 128,809 | -5.40% |
| TLS 1.3 16 KiB | 225,924 | 186,424 | -18.07% |
| TLS 1.3 bad tag | 5,469,282 | 2,835,227 | -48.98% |

| Client operation | Allocations | Bytes allocated | Reallocations | Growth in bytes | Net live bytes | Peak bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 full | 90 / 4 | 26,820.94 / 7,760 | 13.5 / 0 | 3,205.38 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.2 cache fill | 69 / 4 | 22,902 / 7,760 | 8.62 / 0 | 2,809.5 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 resumed | 69 / 4 | 22,902 / 7,760 | 8.34 / 0 | 2,770.81 / 0 | 0 / 0 | 12,495 / 6,528 |
| TLS 1.2 64 B | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 93 / 0 |
| TLS 1.2 16 KiB | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,413 / 0 |
| TLS 1.2 bad tag | 93 / 7 | 26,896.5 / 7,830 | 13.5 / 0 | 3,193 / 0 | 0 / 0 | 12,443 / 6,528 |
| TLS 1.3 full | 116 / 5 | 31,234.88 / 8,667 | 8.59 / 0 | 2,843.12 / 0 | 0 / 0 | 13,563 / 7,354 |
| TLS 1.3 cache fill | 124 / 7 | 30,611 / 8,769 | 14.75 / 0 | 5,585.5 / 0 | 3,762 / 192 | 17,239 / 7,584 |
| TLS 1.3 resumed | 124 / 7 | 30,611 / 8,769 | 14.88 / 0 | 5,575.38 / 0 | 0 / 0 | 13,477 / 7,392 |
| TLS 1.3 64 B | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 86 / 0 |
| TLS 1.3 16 KiB | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 | 0 / 0 | 16,406 / 0 |
| TLS 1.3 bad tag | 119 / 8 | 31,303.5 / 8,737 | 8.5 / 0 | 2,834.5 / 0 | 0 / 0 | 13,563 / 7,354 |

## Reproduction

```powershell
py tools/tls-reference/run.py --native-only --require-candidate --rejections --pairs 96
py tools/tls-reference/run.py --records
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
foreach ($target in 'x86_64-win7-windows-msvc', 'i686-win7-windows-msvc') {
    cargo +nightly test '-Zbuild-std=std,panic_abort' --locked --offline --target $target -p deadlib-net --no-default-features --features native-tls --lib -- tls::record:: tls::client::
}
```

The [application](2026-12-13-tls-application.md) still defaults to Rustls. The comparison covers the listed cases. Broader interoperability testing and independent cryptographic review remain open.
