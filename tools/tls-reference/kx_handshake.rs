//! In-memory full handshakes with identical server configuration and
//! independent client providers, followed by an application-data check.
use rustls::{
    ClientConfig, ClientConnection, NamedGroup, RootCertStore, ServerConfig, ServerConnection,
    crypto::{SupportedKxGroup, aws_lc_rs::default_provider},
};
use std::{
    io::{Read, Write},
    sync::Arc,
};
fn handshake(c: &Arc<ClientConfig>, s: &Arc<ServerConfig>) -> (ClientConnection, ServerConnection) {
    let mut client = ClientConnection::new(c.clone(), "localhost".try_into().unwrap()).unwrap();
    let mut server = ServerConnection::new(s.clone()).unwrap();
    crate::memory::handshake(&mut client, &mut server);
    (client, server)
}

type Group = &'static dyn SupportedKxGroup;
type Version = &'static rustls::SupportedProtocolVersion;

#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    label: &str,
    versions: &[Version],
    v: Version,
    reference: &[Group],
    candidate: &[Group],
    server: &[Group],
    expected: NamedGroup,
    measure: bool,
) {
    let name = if v.version == rustls::ProtocolVersion::TLSv1_3 {
        "tls13"
    } else {
        "tls12"
    };
    let mut roots = RootCertStore::empty();
    roots.add(std::fs::read("ca.der").unwrap().into()).unwrap();

    let config = |groups: &[Group]| {
        let mut provider = default_provider();
        provider.kx_groups = groups.to_vec();
        let mut c = ClientConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(versions)
            .unwrap()
            .with_root_certificates(roots.clone())
            .with_no_client_auth();
        c.resumption = rustls::client::Resumption::disabled();
        Arc::new(c)
    };
    let reference = config(reference);
    let candidate = config(candidate);
    let mut provider = default_provider();
    if !server.is_empty() {
        provider.kx_groups = server.to_vec();
    }
    let mut peer = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[v])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![std::fs::read("leaf.der").unwrap().into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(std::fs::read("key.der").unwrap()).into(),
        )
        .unwrap();
    peer.send_tls13_tickets = 0;
    peer.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    let peer = Arc::new(peer);
    for c in [&reference, &candidate] {
        let (mut client, mut server) = handshake(c, &peer);
        assert_eq!(client.protocol_version(), Some(v.version));
        assert_eq!(
            client.negotiated_key_exchange_group().unwrap().name(),
            expected
        );
        assert_eq!(client.handshake_kind(), Some(rustls::HandshakeKind::Full));
        let mut wire = Vec::new();
        client.writer().write_all(b"proof").unwrap();
        client.write_tls(&mut wire).unwrap();
        assert_eq!(server.read_tls(&mut &wire[..]).unwrap(), wire.len());
        server.process_new_packets().unwrap();
        let mut msg = [0; 5];
        server.reader().read_exact(&mut msg).unwrap();
        assert_eq!(&msg, b"proof");
    }
    eprintln!("{name} authenticated {label} handshake and record passed");
    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    if measure && std::env::args().nth(1).is_some() {
        crate::counter::compare(
            &format!("{label}_{name}_handshake"),
            // The shared AWS-LC server refreshes RSA blinding every
            // 32 private operations. Cover a full period on each side.
            // Average over more independently randomized ClientHello
            // layouts for the large key shares in the heap build.
            if cfg!(feature = "allocations") && matches!(label, "mlkem768" | "hybrid") {
                992
            } else {
                32
            },
            || {
                std::hint::black_box(handshake(&reference, &peer));
            },
            || {
                std::hint::black_box(handshake(&candidate, &peer));
            },
        );
    }
}
