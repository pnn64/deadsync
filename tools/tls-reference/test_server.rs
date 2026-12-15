use rustls::{ServerConfig, version};
use std::sync::Arc;

pub(super) fn server(provider: rustls::crypto::CryptoProvider, tls12: bool) -> ServerConfig {
    server_from(provider, tls12, std::path::Path::new("."))
}
pub(super) fn server_from(
    provider: rustls::crypto::CryptoProvider,
    tls12: bool,
    dir: &std::path::Path,
) -> ServerConfig {
    configure(provider, tls12, dir, false)
}

pub(super) fn configure(
    provider: rustls::crypto::CryptoProvider,
    tls12: bool,
    dir: &std::path::Path,
    optional_auth: bool,
) -> ServerConfig {
    let mut chain = vec![std::fs::read(dir.join("leaf.der")).unwrap().into()];
    if dir.join("intermediate.der").is_file() {
        chain.push(std::fs::read(dir.join("intermediate.der")).unwrap().into());
    }
    let v = if tls12 {
        &version::TLS12
    } else {
        &version::TLS13
    };
    let provider = Arc::new(provider);
    let builder = ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[v])
        .unwrap();
    let builder = if optional_auth {
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(std::fs::read(dir.join("ca.der")).unwrap().into())
            .unwrap();
        let verify =
            rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider)
                .allow_unauthenticated()
                .build()
                .unwrap();
        builder.with_client_cert_verifier(verify)
    } else {
        builder.with_no_client_auth()
    };
    let ocsp = if optional_auth {
        vec![1, 2, 3]
    } else {
        Vec::new()
    };
    let mut config = builder
        .with_single_cert_with_ocsp(
            chain,
            rustls::pki_types::PrivatePkcs8KeyDer::from(
                std::fs::read(dir.join("key.der")).unwrap(),
            )
            .into(),
            ocsp,
        )
        .unwrap();
    config.send_tls13_tickets = 1;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config
}
