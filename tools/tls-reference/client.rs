use rustls::{ClientConfig, client::Resumption, pki_types::ServerName};
use std::io::{self, Read, Write};
use std::sync::Arc;

/// One instance owns a reusable configuration and its session cache.
/// A transport can itself be encrypted (CONNECT through an HTTPS proxy).
pub trait Client: Sized {
    fn new(test_ca: Option<&[u8]>, resume: bool) -> Self;
    fn open<S: Read + Write>(&self, host: &str, transport: S) -> io::Result<impl Read + Write>;
}

pub struct Reference(pub Arc<ClientConfig>);

impl Client for Reference {
    fn new(test_ca: Option<&[u8]>, resume: bool) -> Self {
        let mut store = super::roots::store();
        if let Some(ca) = test_ca {
            store.add(ca.into()).unwrap();
        }
        // Match deadlib-net's default provider selection and protocol list.
        #[allow(deprecated)]
        let mut config = ClientConfig::builder()
            .with_root_certificates(store)
            .with_no_client_auth();
        if !resume {
            config.resumption = Resumption::disabled();
        }
        Self(Arc::new(config))
    }

    fn open<S: Read + Write>(&self, host: &str, transport: S) -> io::Result<impl Read + Write> {
        let name = ServerName::try_from(host.to_owned()).map_err(io::Error::other)?;
        let conn = rustls::ClientConnection::new(self.0.clone(), name).map_err(io::Error::other)?;
        Ok(Box::new(rustls::StreamOwned::new(conn, transport)))
    }
}

// Replace only this alias with an independent implementation of Client
// to run a candidate against the pinned reference and the same peer.
pub type Candidate = Reference;
