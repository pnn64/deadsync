//! Compile the production HTTP and WebSocket code against the old Rustls
//! transport for side-by-side measurements. Only this tool links the oracle.
#[path = "../../crates/deadlib-net/src/http/mod.rs"]
mod http;
mod roots;
mod tls_config;
#[path = "../../crates/deadlib-net/src/websocket.rs"]
pub mod websocket;

pub use http::{Error as HttpError, HttpAgent, Response};
pub use rustls::ClientConfig as TlsClientConfig;
pub use tls::TlsConnection;
pub use tls_config::TlsConfigBuilder;

mod tls {
    use super::{TlsClientConfig, TlsConfigBuilder};
    use rustls::{ClientConnection, StreamOwned, pki_types::ServerName};
    use std::{
        io::{self, Read, Write},
        sync::{Arc, LazyLock},
    };

    static DEFAULT: LazyLock<Arc<TlsClientConfig>> =
        LazyLock::new(|| Arc::new(TlsConfigBuilder::default().build()));

    pub struct TlsConnection<S: Read + Write>(StreamOwned<ClientConnection, S>);

    pub(super) fn open<S: Read + Write>(
        config: Option<&Arc<TlsClientConfig>>,
        host: &str,
        transport: S,
    ) -> io::Result<Box<TlsConnection<S>>> {
        let name = ServerName::try_from(host.to_owned()).map_err(io::Error::other)?;
        let conn = ClientConnection::new(config.unwrap_or(&DEFAULT).clone(), name)
            .map_err(io::Error::other)?;
        Ok(Box::new(TlsConnection(StreamOwned::new(conn, transport))))
    }

    impl<S: Read + Write> TlsConnection<S> {
        pub(super) fn transport(&self) -> &S {
            &self.0.sock
        }
    }

    impl<S: Read + Write> Read for TlsConnection<S> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            self.0.read(out)
        }
    }

    impl<S: Read + Write> Write for TlsConnection<S> {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0.write(data)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }
}
