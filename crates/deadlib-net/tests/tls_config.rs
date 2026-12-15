use deadlib_net::{HttpAgent, TlsClientConfig, TlsConfigBuilder, websocket};
use std::io::ErrorKind;
use std::sync::Arc;

#[test]
fn the_same_config_can_be_shared_with_https_and_wss() {
    let tls: Arc<TlsClientConfig> = Arc::new(
        TlsConfigBuilder::default()
            .with_root_certificates(std::iter::empty::<&[u8]>())
            .unwrap()
            .alpn_protocols(&[b"http/1.1"])
            .unwrap()
            .enable_sni(false)
            .resumption(false)
            .build(),
    );
    let agent = HttpAgent::config_builder().tls_config(tls.clone()).build();
    assert_eq!(Arc::strong_count(&tls), 2);
    drop(agent);
    assert_eq!(Arc::strong_count(&tls), 1);
    let _upgrade: fn(
        &str,
        std::net::TcpStream,
        websocket::Limits,
        Arc<TlsClientConfig>,
    ) -> Result<websocket::Socket, websocket::Error> = websocket::client_with_tls_config;
    let _: Arc<deadlib_net::Connector> = tls;
}

#[test]
fn validates_inputs_before_connecting() {
    for input in [&[][..], &[0x30, 0], &[1, 2, 3]] {
        assert_eq!(
            TlsConfigBuilder::default()
                .add_root_certificate(input)
                .err()
                .unwrap()
                .kind(),
            ErrorKind::InvalidData
        );
    }
    let full = [7; 255];
    let mut list = vec![&full[..]; 255];
    list.push(&full[..252]);
    let valid = TlsConfigBuilder::default().alpn_protocols(&list).unwrap();
    valid.alpn_protocols(&[]).unwrap();
    list[255] = &full[..253];
    for invalid in [&[&[][..]][..], &[&[0; 256][..]], &list] {
        let err = TlsConfigBuilder::default()
            .alpn_protocols(invalid)
            .err()
            .unwrap();
        assert_eq!(err.kind(), ErrorKind::InvalidInput);
        assert_eq!(err.to_string(), "invalid ALPN protocol list");
    }
}
