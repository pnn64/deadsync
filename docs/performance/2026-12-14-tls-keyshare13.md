# TLS 1.3 key shares and retries

The first comparison found that both clients rejected the malformed server shares, but the native client often returned a generic error without sending the peer an alert. The [ServerHello parser](../../crates/deadlib-net/src/tls/hello/server.rs) now distinguishes framing errors from group selection errors. The [client](../../crates/deadlib-net/src/tls/client/handshake.rs) also sends a plaintext fatal alert if agreement fails before it has handshake traffic keys.

## Compatibility

The [in-memory peer](../../tools/tls-reference/keyshare13.rs) echoes the client's random session ID and can request a new group before sending the final message. It compares the error kind, complete message and exact outbound alert bytes against Rustls 0.23.49 with AWS-LC. Each reference result must be InvalidData and contain a single fatal alert.

All 78 comparisons matched. Each of 39 cases ran with 16 KiB and seven-byte read limits. These messages precede certificate authentication, so running the same cases with different certificate fixtures does not increase coverage.

| Server input | Client result | Peer alert |
| --- | --- | --- |
| Missing key_share in ServerHello | MissingKeyShare | MissingExtension |
| Missing group, truncated length, empty key or trailing bytes | Field-specific decoding error | DecodeError |
| Complete duplicate key_share | DuplicateExtension(51) | IllegalParameter |
| Truncated duplicate key_share payload | MessageTooShort | DecodeError |
| Unknown group or a share offered only before retry | WrongGroupForKeyShare | IllegalParameter |
| Invalid P-384 or X25519MLKEM768 share | InvalidKeyShare | IllegalParameter |
| Invalid X25519 or P-256 share after retry | InvalidKeyShare | IllegalParameter |
| Retry without changes or with an offered or unknown group | Invalid retry reason | IllegalParameter |
| Second HelloRetryRequest | Unexpected handshake message | UnexpectedMessage |

The parser checks each extension's outer length before checking for duplicates. It finishes decoding the list before comparing the selected group with the current offer. After a retry, a group from the first ClientHello alone cannot satisfy that check. The native tests also check that the newly requested group reaches the key agreement stage.

## Windows x64 performance

The four new workloads use prebuilt ServerHello records with an empty session ID. The harness checks the expected alert and equal errors before timing. Each operation creates a client connection, generates the initial shares, processes the reply, emits the alert and formats the error. Both configurations are reused. The measurements include no network I/O or certificate validation.

The release build used optimization level 3, fat LTO and one codegen unit. Each row gives median client-thread cycles per operation over 96 paired batches of four attempts with alternating execution order. The change is the median paired ratio minus one.

| TLS 1.3 rejection | Rustls cycles | Native cycles | Change |
| --- | ---: | ---: | ---: |
| Missing share | 2,020,525 | 274,924 | -86.55% |
| Truncated share | 1,872,445 | 244,907 | -86.59% |
| Invalid P-384 | 1,877,603 | 262,220 | -85.84% |
| Invalid X25519MLKEM768 | 2,451,486 | 396,390 | -83.83% |

These are whole-operation comparisons against Rustls. They do not isolate the cost of the parser changes. The same run used loopback sockets for the successful TLS 1.3 controls. The native client used 53.11% fewer cycles for full handshakes and 33.35% fewer for resumed handshakes.

The allocator build counted Rust heap activity for 32 attempts per workload after warmup. Each pair below gives Rustls / native per operation. Both clients ended each batch with zero net live bytes. The counters exclude AWS-LC's internal C allocations.

| TLS 1.3 rejection | Allocations | Bytes requested | Reallocation growth in bytes |
| --- | ---: | ---: | ---: |
| Missing share | 42 / 6 | 20,288 / 6,640 | 2,799.12 / 0 |
| Truncated share | 38 / 6 | 19,212 / 6,656 | 2,802.81 / 0 |
| Invalid P-384 | 47 / 6 | 20,553 / 6,640 | 2,801.31 / 0 |
| Invalid X25519MLKEM768 | 49 / 6 | 21,640 / 7,434 | 2,792.31 / 0 |

## Platform checks

The native networking crate passed compile checks for 32-bit Windows, ARM64 Windows, Linux and macOS, and x86-64 Linux, FreeBSD and macOS. Tests for the Windows 7 targets ran on the Windows development host. The x64 binary passed 93 client, hello and certificate tests and the x86 binary passed 89. This leaves runtime compatibility on Windows 7 unverified.

## Reproduction

The focused test needs no certificates, external service or Python installation. The full command also runs the [TLS 1.2 checks](2026-12-14-tls-keyshare.md), loopback controls and allocator build.

```powershell
cargo test --locked --offline --manifest-path tools/tls-reference/Cargo.toml --target-dir target/tls-check --no-default-features --features comparison --bin tls-reference keyshare13 -- --nocapture
py tools/tls-reference/run.py --native-only --require-candidate --keyshare --pairs 96
```
