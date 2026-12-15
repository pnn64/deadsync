# TLS write errors and recovery

The [native stream](../../crates/deadlib-net/src/tls/client/stream.rs) previously returned BrokenPipe after accepting and sealing a 32,769-byte message if the first socket write failed. The reference returned the accepted count. Retrying the plaintext could not restore the old record sequence.

The stream now returns the accepted count and retains only unsent ciphertext. Subsequent I/O retries the transport and reports a continuing error. A caller can read already buffered plaintext first. A failed transport flush leaves previously written bytes consumed. TLS protocol failures still terminate the stream.

## Behavior

The [loopback test](../../tools/tls-reference/writes.rs) injects BrokenPipe, ConnectionReset, TimedOut and Interrupted after 0, 3, 27, 16,406, 16,413 or 32,767 bytes. Two further cases return zero from the transport write. One fails the transport flush. Each case restores transport service and verifies the decrypted message and trailing marker. The [unit tests](../../crates/deadlib-net/src/tls/client/tests.rs) also switch error kinds between calls and verify the peer's record sequence.

The RSA and P-256 fixtures each exercise TLS 1.2, TLS 1.3 and TLS 1.3 with a queued KeyUpdate. Both clients passed all 162 injected failure cases and the earlier 180 [write and backpressure cases](2026-12-14-tls-writes.md). The recoverable socket in the fixture tests retry behavior. A real disconnected TCP socket may remain unusable.

## Performance

The Windows x64 release comparison uses Rustls 0.23.49 with AWS-LC and the native client. The peer runs on a separate thread. A 64-byte write fails before sending any bytes. A 32,769-byte write fails after 16,413 bytes. Both cases time the write, a failed flush, a successful retry and a one-byte acknowledgment after the peer checks the plaintext. Ordinary echoes include the complete reply instead.

Cycle columns give medians per operation over 48 alternating pairs. Change is the median paired ratio minus one. Heap columns show Rustls / native per operation from a separate allocator build. The counters cover client-thread Rust allocations after warmup and exclude C allocations and stack space. Growth counts positive reallocation deltas. The first stall can allocate space for unsent ciphertext. The [cold allocation measurements](2026-12-14-tls-writes.md#blocked-sockets) describe this cost.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Initial B | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS 1.2 64 B recovery | 134,475 | 124,350 | -7.64% | 2 / 0 | 94 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 32,769 B recovery | 261,589 | 217,391 | -17.14% | 4 / 0 | 32,857 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 64 B echo | 131,233 | 122,618 | -7.02% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16 KiB echo | 219,006 | 167,334 | -22.34% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 16 KiB + 1 B echo | 228,589 | 192,412 | -15.98% | 4 / 0 | 32,828 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 64 KiB echo | 482,276 | 382,534 | -20.51% | 8 / 0 | 131,188 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 64 KiB + 1 B echo | 472,738 | 405,492 | -14.19% | 10 / 0 | 131,219 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.2 full handshake | 10,574,879 | 2,764,108 | -73.83% | 90 / 4 | 26,820.69 / 7,744 | 13.41 / 0 | 3,188.12 / 0 |
| TLS 1.2 resumed handshake | 3,320,980 | 1,495,728 | -54.91% | 69 / 4 | 22,902 / 7,744 | 8.62 / 0 | 2,806.81 / 0 |
| TLS 1.3 64 B recovery | 139,262 | 125,530 | -8.80% | 2 / 0 | 87 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 32,769 B recovery | 297,457 | 227,069 | -23.40% | 4 / 0 | 32,836 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 64 B echo | 137,150 | 125,053 | -8.41% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16 KiB echo | 224,734 | 184,840 | -16.54% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 16 KiB + 1 B echo | 236,151 | 195,893 | -17.14% | 4 / 0 | 32,814 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 64 KiB echo | 450,088 | 391,777 | -12.72% | 8 / 0 | 131,160 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 64 KiB + 1 B echo | 485,146 | 417,023 | -14.75% | 10 / 0 | 131,184 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full handshake | 4,786,582 | 2,302,143 | -52.38% | 116 / 4 | 31,234.94 / 8,570 | 8.53 / 0 | 2,825.19 / 0 |
| TLS 1.3 resumed handshake | 2,719,688 | 1,786,702 | -34.37% | 124 / 4 | 30,611 / 8,608 | 15.19 / 0 | 5,597.50 / 0 |
| TLS 1.3 64 KiB with KeyUpdate | 594,745 | 492,363 | -17.77% | 22 / 0 | 131,673 / 0 | 4 / 0 | 28,672 / 0 |

## Reproduction

The application still defaults to Rustls. The [compatibility notes](2026-12-14-tls-compatibility.md) describe the remaining differences in connection setup and public configuration.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --native-only --require-candidate --writes --pairs 48
```
