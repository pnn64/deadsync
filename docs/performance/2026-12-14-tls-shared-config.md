# Sharing TLS settings between HTTPS and WebSockets

> This report predates the removal of the TLS feature flags. See the [production configuration and release checks](2026-12-15-tls-production.md) for current commands.

`deadlib_net::TlsConfigBuilder` builds the same settings in default, native-only and dual-feature builds. Pass an Arc to both consumers to share the session cache.

```rust
use deadlib_net::{HttpAgent, TlsConfigBuilder, websocket};
use std::{net::TcpStream, sync::Arc};

fn clients(
    ca_der: &[u8],
    socket: TcpStream,
    url: &str,
) -> Result<(HttpAgent, websocket::Socket), Box<dyn std::error::Error>> {
    let tls = Arc::new(
        TlsConfigBuilder::default()
            .with_root_certificates([ca_der])?
            .alpn_protocols(&[b"http/1.1"])?
            .enable_sni(true)
            .resumption(true)
            .build(),
    );
    let agent = HttpAgent::config_builder().tls_config(tls.clone()).build();
    let ws = websocket::client_with_tls_config(url, socket, websocket::Limits::default(), tls)?;
    Ok((agent, ws))
}
```

The example trusts only the supplied CA. Use `add_root_certificate(ca_der)` to retain the shipped roots. An empty replacement rejects all chains. Defaults enable SNI and resumption and advertise no ALPN. The HTTP client uses the configuration for HTTPS proxies and destinations. Disabling SNI still requires the certificate to match the host. Both builders accept [ordered cipher suites](2026-12-15-tls-cipher-suites.md). Both builders support an optional [client time provider](2026-12-15-tls-client-clock.md) for certificate and session validity.

| Build | TlsClientConfig | Builder implementation |
| --- | --- | --- |
| Default or both features | rustls::ClientConfig | [Rustls settings](../../tools/tls-reference/tls_config.rs) |
| Native only | deadlib_net::Connector | [Native settings](../../crates/deadlib-net/src/tls/client/connector.rs) |

The existing `tls_config(Arc<rustls::ClientConfig>)` signature is unchanged with Rustls enabled. The native-only builder is an alias for ConnectorBuilder. Neither path translates a custom verifier, cryptographic provider or client identity to the other implementation. Code using those Rustls-specific features still needs Rustls. The [local CA import checks](2026-12-15-tls-root-import.md) cover error messages for malformed root certificates.

## Verification

The [API tests](../../crates/deadlib-net/tests/tls_config.rs) check configuration types, ownership, invalid DER and the ALPN length limits in all three builds. They also passed on the Windows 7 x64 target on the Windows build host.

The [loopback checks](../../tools/tls-reference/checks.rs) open HTTPS and then WSS on separate sockets for the same host. The server verifies ALPN, SNI and the handshake kind for all four SNI and resumption combinations. A fifth case checks that replacing the root set removes a previously added test CA. Each set ran under TLS 1.2 and 1.3 with P-256, P-384, P-521, RSA and Ed25519 fixtures in native-only debug and dual-feature release builds.

## Windows x64 release results

The private-root case configures one CA, two ALPN protocols and disabled SNI. The extended-root case adds a CA to the shipped set. Configured handshakes use the private-root settings. The [application workloads](../../tools/tls-reference/applications.rs) use public HTTPS and WSS transports on both sides. The dual-feature benchmark selects the native connector explicitly for the native side. Other rows repeat the [previous workloads](2026-12-14-tls-open-entropy.md).

The reference is Rustls 0.23.49 with AWS-LC. Both builds use optimization level 3, fat LTO and one codegen unit. Each timing is the median client-thread cycles per operation over 48 alternating pairs. Change is the median paired ratio minus one. The loopback server runs on another thread. Full and resumed rows include opening a socket and exchanging a byte. HTTPS polls and WSS messages use established connections.

Heap entries show Rustls / native per operation from a separate instrumented executable linked with the same release libraries. Bytes count initial requests. Growth sums positive reallocation deltas. Rust allocator counters exclude internal C allocations and stack storage.

| Workload | Rustls cycles | Native cycles | Change | Allocations | Bytes | Reallocations | Growth B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Private roots | 4,219 | 1,393 | -67.05% | 18 / 6 | 15,954 / 458 | 0 / 0 | 0 / 0 |
| Extended roots | 5,203 | 918 | -82.39% | 15 / 4 | 23,956 / 410 | 0 / 0 | 0 / 0 |
| TLS 1.2 full (configured) | 11,042,633 | 2,991,922 | -72.93% | 100 / 4 | 27,026.06 / 7,760 | 13.47 / 0 | 3,194.56 / 0 |
| TLS 1.2 resumed (configured) | 3,581,609 | 1,676,458 | -53.07% | 79 / 4 | 23,107 / 7,760 | 8.47 / 0 | 2,784.69 / 0 |
| TLS 1.3 full (configured) | 4,837,835 | 2,674,004 | -45.16% | 126 / 4 | 31,440.03 / 8,586 | 8.44 / 0 | 2,825 / 0 |
| TLS 1.3 resumed (configured) | 2,524,524 | 1,609,264 | -36.54% | 134 / 4 | 30,816 / 8,624 | 15.06 / 0 | 5,613.75 / 0 |
| TLS 1.2 HTTPS | 155,399 | 146,019 | -5.79% | 6 / 4 | 989 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.2 WSS | 134,588 | 124,700 | -7.55% | 2 / 0 | 79 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 HTTPS | 153,725 | 145,134 | -5.67% | 6 / 4 | 982 / 807 | 0 / 0 | 0 / 0 |
| TLS 1.3 WSS | 134,032 | 124,577 | -7.53% | 2 / 0 | 72 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 full | 10,674,505 | 2,761,749 | -74.03% | 90 / 4 | 26,821.25 / 7,744 | 13.53 / 0 | 3,201.62 / 0 |
| TLS 1.2 resumed | 3,322,022 | 1,526,897 | -53.91% | 69 / 4 | 22,902 / 7,744 | 8.53 / 0 | 2,796.94 / 0 |
| TLS 1.2 64 B | 136,779 | 124,409 | -8.48% | 2 / 0 | 157 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.2 16 KiB | 219,143 | 175,377 | -20.12% | 2 / 0 | 32,797 / 0 | 4 / 0 | 28,672 / 0 |
| TLS 1.3 full | 4,870,650 | 2,450,333 | -49.53% | 116 / 4 | 31,234.97 / 8,570 | 8.34 / 0 | 2,811.25 / 0 |
| TLS 1.3 resumed | 2,802,494 | 1,903,614 | -32.16% | 124 / 4 | 30,611 / 8,608 | 15 / 0 | 5,594.12 / 0 |
| TLS 1.3 64 B | 139,238 | 128,291 | -8.51% | 2 / 0 | 150 / 0 | 0 / 0 | 0 / 0 |
| TLS 1.3 16 KiB | 226,243 | 184,356 | -19.16% | 2 / 0 | 32,790 / 0 | 4 / 0 | 28,672 / 0 |
| Open and drop | 2,038,822 | 2,932 | -99.86% | 32 / 1 | 14,960 / 1,216 | 7.59 / 0 | 2,789.25 / 0 |
| Open and send | 1,985,964 | 278,854 | -86.12% | 33 / 3 | 19,056 / 7,360 | 7.5 / 0 | 2,791.88 / 0 |
| TLS 1.2 full, interrupted reads | 11,066,038 | 2,975,048 | -73.11% | 90 / 5 | 26,852.88 / 10,032 | 20.47 / 0 | 19,577.25 / 0 |
| TLS 1.2 full, interrupted client write | 11,048,477 | 3,042,380 | -72.56% | 90 / 5 | 26,821.31 / 10,000 | 13.53 / 0 | 3,209.38 / 0 |
| TLS 1.2 first write | 11,151,643 | 3,056,757 | -72.52% | 92 / 7 | 26,934.5 / 15,895 | 15.69 / 0 | 7,320.56 / 0 |
| TLS 1.2 first read | 11,205,118 | 3,073,960 | -72.43% | 90 / 5 | 26,836.88 / 15,864 | 15.53 / 0 | 7,308.94 / 0 |
| TLS 1.2 paused ServerHello | 11,236,316 | 3,093,414 | -72.40% | 90 / 5 | 26,837.19 / 15,864 | 15.53 / 0 | 7,311 / 0 |
| TLS 1.2 interrupted send | 11,369,057 | 3,164,257 | -72.49% | 90 / 5 | 26,821.12 / 15,848 | 13.44 / 0 | 3,190.31 / 0 |
| TLS 1.2 renewal, interrupted reads | 3,923,316 | 1,844,486 | -53.03% | 72 / 5 | 24,142 / 10,192 | 18.12 / 0 | 23,429.69 / 0 |
| TLS 1.2 renewal, interrupted Finished | 3,832,415 | 1,884,928 | -50.77% | 72 / 5 | 24,110 / 10,160 | 9.12 / 0 | 2,979.31 / 0 |
| TLS 1.3 first write | 5,119,645 | 2,857,231 | -44.00% | 118 / 7 | 31,348.22 / 16,721 | 10.47 / 0 | 6,923.62 / 0 |
| TLS 1.3 first read | 4,822,415 | 2,335,535 | -50.99% | 116 / 5 | 31,251.12 / 16,690 | 10.59 / 0 | 6,924.81 / 0 |
| TLS 1.3 paused ServerHello | 4,842,362 | 2,439,989 | -50.16% | 116 / 5 | 31,251 / 16,690 | 10.44 / 0 | 6,920.88 / 0 |
| TLS 1.3 interrupted protected reads | 5,144,861 | 2,654,358 | -48.80% | 116 / 5 | 31,266.88 / 9,834 | 14.66 / 0 | 15,126.62 / 0 |
| TLS 1.3 interrupted Finished | 5,054,481 | 2,674,608 | -46.97% | 116 / 5 | 31,235.06 / 9,802 | 8.44 / 0 | 2,828.25 / 0 |
| TLS 1.3 blocked Finished + read timeout | 5,056,402 | 2,627,168 | -48.08% | 116 / 5 | 31,235.03 / 9,802 | 8.56 / 0 | 2,828.31 / 0 |
| TLS 1.3 interrupted send | 5,086,583 | 2,742,296 | -45.43% | 116 / 5 | 31,234.88 / 16,674 | 8.53 / 0 | 2,823.81 / 0 |
| TLS 1.3 interrupted retry send | 5,209,064 | 2,622,668 | -49.84% | 114 / 7 | 30,377.22 / 18,280 | 17.47 / 0 | 3,537.56 / 0 |

## Limits

Rustls remains the production default. These checks cover the settings used by the shared builder and the scripted transport operations. They do not establish parity for arbitrary Rustls configurations or all nonblocking I/O sequences.

```powershell
cargo test --locked --offline -p deadlib-net --no-default-features --features native-tls
py tools/tls-reference/run.py --require-candidate --configuration --pairs 48
py tools/tls-reference/run.py --require-candidate --pairs 48
py tools/tls-reference/run.py --require-candidate --applications --pairs 48
py tools/tls-reference/run.py --require-candidate --paused --pairs 48
```
