# Native TLS configuration and client diagnostics

The [shared configuration builder](2026-12-14-tls-shared-config.md) now supports the same calling code in both builds. The native-only build accepts an `Arc<TlsClientConfig>` through `HttpAgent::config_builder().tls_config(...)`. The type is the first-party [Connector](../../crates/deadlib-net/src/tls/client/connector.rs). The default build and builds enabling both TLS features retain the existing `Arc<rustls::ClientConfig>` signature. No third-party packages were added. The native feature uses the existing workspace logging facade directly.

## Using a private CA

This example uses only the supplied CA. To extend the shipped roots instead, call `add_root_certificate(ca_der)` in place of `with_root_certificates([ca_der])`. The same configuration can be shared with `websocket::client_with_tls_config` for WSS.

```rust
use deadlib_net::{HttpAgent, TlsConfigBuilder};
use std::sync::Arc;

fn agent(ca_der: &[u8]) -> std::io::Result<HttpAgent> {
    let tls = TlsConfigBuilder::default()
        .with_root_certificates([ca_der])?
        .alpn_protocols(&[b"http/1.1"])?
        .enable_sni(true)
        .resumption(true)
        .build();
    Ok(HttpAgent::config_builder().tls_config(Arc::new(tls)).build())
}
```

By default the connector uses the shipped roots, enables DNS SNI and session resumption, and offers no ALPN. An empty replacement store rejects every chain. Disabling SNI only suppresses the server name extension. Verification still checks the original host. Each connector owns its trust settings and session cache. It copies subject, public key and name constraints from each custom CA once. Protocol names are validated and encoded once. A stream can read the negotiated protocol after the caller drops the source buffers and the connector.

## Behavior checks

* [Loopback comparisons](../../tools/tls-reference/configuration.rs) use TLS 1.2 and 1.3 with RSA and ECDSA certificates. They drop temporary inputs before connecting, check SNI and ALPN at the peer, exercise enabled and disabled resumption, and reject an empty store and mismatched host. The [HTTP and WebSocket checks](../../tools/tls-reference/checks.rs) cover pooled connections, nested HTTPS proxy connections and upgrade behavior.
* The [trust comparison](../../tools/tls-reference/trust.rs) checks the owned and borrowed paths against Rustls for 37 outcomes, including constrained roots, alternate chains, invalid signatures and excluded names.
* [Logging tests](../../crates/deadlib-net/tests/tls_logging.rs) exercise live level changes and DNS, IPv4 and IPv6 destinations. The loopback comparison matches the ordered debug messages for session lookup, suite choice and ALPN on `rustls::client::hs`. It includes a binary protocol name. No traffic secrets or ticket contents are logged.
* Rustls remains the default. Callers using concrete Rustls types must adapt their configuration to use the native feature. Arbitrary Rustls providers, custom verifiers, mutual TLS and complete internal trace output have no equivalent here. Independent cryptographic review and physical ARM64 and Windows 7 validation remain open.

## Windows x86-64 measurements

The [release comparison](../../tools/tls-reference/bench.rs) uses Rustls 0.23.49 with AWS-LC, an ECDSA P-256 test CA and loopback server, and an Intel Xeon E5-2696 v4. Builds use opt-level 3, fat LTO and one codegen unit. Each row gives the client thread's median cycles per operation and the median paired ratio minus one across 96 alternating pairs. Each half of every run had a lower paired median for the native client. Wall time varies with local scheduling.

The last three columns show Rustls / native values. Allocation measurement uses a separate build. All native rows had zero reallocations, zero growth from reallocation and zero steady-state live byte change. The server runs on a separate thread.

### Custom policy

The first two rows build and drop a shared client configuration. The private root case offers two protocol names with SNI off. The extended root case adds a CA to the default store. Batches use 1,024 and 256 operations respectively, capped at 1,000 for heap counting. Connection rows use the private configuration with HTTP/1.1 selected, four TCP connections per timing batch and 32 per allocation sample. Each connection exchanges a one-byte echo.

| Workload | Rustls cycles | Native cycles | Paired change | Allocations/op | Allocated B/op | Growth B/op |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Private root and ALPN | 4,442 | 1,072 | -75.87% | 21 / 5 | 16,506.00 / 442 | 0.00 / 0 |
| Shipped roots plus one CA | 6,049 | 756 | -87.49% | 15 / 3 | 23,884.00 / 394 | 8,064.00 / 0 |
| 1.2 full | 10,331,810 | 2,670,217 | -74.12% | 100 / 4 | 27,026.06 / 7,744 | 3,230.06 / 0 |
| 1.2 resumed | 3,290,086 | 1,452,816 | -55.91% | 79 / 4 | 23,107.00 / 7,744 | 2,807.06 / 0 |
| 1.3 full | 4,674,005 | 2,242,714 | -52.09% | 126 / 5 | 31,439.88 / 8,651 | 2,821.06 / 0 |
| 1.3 resumed | 2,674,416 | 1,770,844 | -34.44% | 134 / 7 | 30,816.00 / 8,753 | 5,615.62 / 0 |

During the first eight TLS 1.3 resumptions after priming, Rustls retained 3,762 bytes and the native client retained 192 bytes across the batch. Neither client retained additional bytes in the steady-state sample.

### Default negotiation with a test CA

This comparison extends the shipped roots with the fixture CA, leaves SNI enabled and sends no ALPN. The established socket cases use 32 round trips per batch.

| Workload | Rustls cycles | Native cycles | Paired change | Allocations/op | Allocated B/op | Growth B/op |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1.2 full | 10,619,958 | 2,858,028 | -73.11% | 90 / 4 | 26,821.06 / 7,728 | 3,206.31 / 0 |
| 1.2 resumed | 3,368,420 | 1,566,077 | -53.65% | 69 / 4 | 22,902.00 / 7,728 | 2,787.06 / 0 |
| 1.2 echo 64 B | 134,807 | 125,571 | -7.64% | 2 / 0 | 157.00 / 0 | 0.00 / 0 |
| 1.2 echo 16 KiB | 223,979 | 173,518 | -22.77% | 2 / 0 | 32,797.00 / 0 | 28,672.00 / 0 |
| 1.3 full | 4,947,530 | 2,518,378 | -48.40% | 116 / 5 | 31,235.03 / 8,635 | 2,808.81 / 0 |
| 1.3 resumed | 2,848,946 | 1,893,050 | -33.87% | 124 / 7 | 30,611.00 / 8,737 | 5,624.00 / 0 |
| 1.3 echo 64 B | 137,006 | 126,775 | -7.17% | 2 / 0 | 150.00 / 0 | 0.00 / 0 |
| 1.3 echo 16 KiB | 224,326 | 181,770 | -18.71% | 2 / 0 | 32,790.00 / 0 | 28,672.00 / 0 |

During the first eight TLS 1.3 resumptions after priming, Rustls retained 3,762 bytes and the native client retained 192 bytes across the batch. Neither client retained additional bytes in the steady-state sample.

## Reproduce

From the repository root with the [reference prerequisites](2026-12-13-tls-comparison.md) installed, run the following commands. The native-only flag keeps Rustls in the reference tool for the peer and baseline.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
cargo test --locked --offline -p deadlib-net --features native-tls
py tools/tls-reference/run.py --trust
py tools/tls-reference/run.py --hello
py tools/tls-reference/run.py --native-only --require-candidate --configuration --pairs 96
py tools/tls-reference/run.py --native-only --require-candidate --pairs 96
```
