use super::roots;
use rustls::{ClientConfig, RootCertStore, client::Resumption};
use std::{io, sync::Arc, time::Duration};

struct Clock<F>(F);
impl<F> std::fmt::Debug for Clock<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Clock")
    }
}
impl<F: Fn() -> Option<u64> + Send + Sync> rustls::time_provider::TimeProvider for Clock<F> {
    fn current_time(&self) -> Option<rustls::pki_types::UnixTime> {
        (self.0)().map(|t| rustls::pki_types::UnixTime::since_unix_epoch(Duration::from_secs(t)))
    }
}

/// Shared TLS configuration for HTTPS and WSS. Default settings use the
/// shipped roots, enable SNI and resumption, and advertise no ALPN protocols.
/// This reproduces the former configuration only for the comparison tool.
pub struct TlsConfigBuilder {
    provider: Option<rustls::ConfigBuilder<ClientConfig, rustls::WantsVerifier>>,
    clock: Option<Arc<dyn rustls::time_provider::TimeProvider>>,
    roots: Option<RootCertStore>,
    protocols: Vec<Vec<u8>>,
    enable_sni: bool,
    resume: bool,
}

impl Default for TlsConfigBuilder {
    fn default() -> Self {
        Self {
            provider: None,
            clock: None,
            roots: None,
            protocols: Vec::new(),
            enable_sni: true,
            resume: true,
        }
    }
}

impl TlsConfigBuilder {
    /// Replace all roots, including the shipped set. An empty set rejects all chains.
    pub fn with_root_certificates(
        mut self,
        roots: impl IntoIterator<Item = impl AsRef<[u8]>>,
    ) -> io::Result<Self> {
        let roots = roots.into_iter();
        self.roots = Some(RootCertStore {
            roots: Vec::with_capacity(roots.size_hint().0),
        });
        for der in roots {
            self = self.add_root_certificate(der.as_ref())?;
        }
        Ok(self)
    }

    /// Add a locally trusted CA in DER format to the current root set.
    pub fn add_root_certificate(mut self, der: &[u8]) -> io::Result<Self> {
        self.roots
            .get_or_insert_with(|| roots::store_with_capacity(1))
            .add(der.into())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Ok(self)
    }

    /// Advertise the given ALPN names in order. Only advertise protocols
    /// the calling transport implements, e.g. HTTP/1.1 for HttpAgent.
    pub fn alpn_protocols(mut self, protocols: &[&[u8]]) -> io::Result<Self> {
        // Each entry includes a one-byte length. The extension also carries
        // a two-byte size for the entire list.
        let mut size = 2;
        for protocol in protocols {
            if protocol.is_empty()
                || protocol.len() > u8::MAX as usize
                || size + 1 + protocol.len() > u16::MAX as usize
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid ALPN protocol list",
                ));
            }
            size += 1 + protocol.len();
        }
        self.protocols = protocols.iter().map(|p| p.to_vec()).collect();
        Ok(self)
    }

    /// Set TLS cipher suite IDs in preference order. Only versions with
    /// at least one configured suite are advertised. An empty list, a
    /// duplicate ID or an unsupported suite returns InvalidInput.
    pub fn cipher_suites(mut self, suites: &[u16]) -> io::Result<Self> {
        let invalid =
            || io::Error::new(io::ErrorKind::InvalidInput, "invalid TLS cipher suite list");
        if suites.is_empty() {
            return Err(invalid());
        }
        // Keep the installed provider's algorithms and key exchange settings.
        #[allow(deprecated)]
        let mut provider = ClientConfig::builder().crypto_provider().as_ref().clone();
        let available = std::mem::take(&mut provider.cipher_suites);
        if suites.len() > available.len() {
            return Err(invalid());
        }
        provider.cipher_suites.reserve_exact(suites.len());
        for (i, &id) in suites.iter().enumerate() {
            if suites[..i].contains(&id) {
                return Err(invalid());
            }
            let suite = available
                .iter()
                .find(|s| u16::from(s.suite()) == id)
                .ok_or_else(invalid)?;
            provider.cipher_suites.push(*suite);
        }
        self.provider = Some(
            ClientConfig::builder_with_provider(Arc::new(provider))
                .with_safe_default_protocol_versions()
                .map_err(|_| invalid())?,
        );
        Ok(self)
    }

    /// Supply trusted Unix time in whole seconds for certificate and session
    /// validity. Return None if time is unavailable. The default uses the
    /// system clock. All connections built from this configuration share it.
    pub fn time_provider(
        mut self,
        provider: impl Fn() -> Option<u64> + Send + Sync + 'static,
    ) -> Self {
        self.clock = Some(Arc::new(Clock(provider)));
        self
    }

    /// Suppressing SNI leaves certificate name checks enabled.
    pub fn enable_sni(mut self, enable: bool) -> Self {
        self.enable_sni = enable;
        self
    }

    /// Enable or disable session resumption and key exchange hints.
    pub fn resumption(mut self, enable: bool) -> Self {
        self.resume = enable;
        self
    }

    /// Build a new configuration with a private session cache.
    pub fn build(self) -> ClientConfig {
        // Preserve the installed process provider used by the original transport.
        #[allow(deprecated)]
        let mut config = self
            .provider
            .unwrap_or_else(ClientConfig::builder)
            .with_root_certificates(self.roots.unwrap_or_else(roots::store))
            .with_no_client_auth();
        if let Some(clock) = self.clock {
            config.time_provider = clock;
        }
        config.enable_sni = self.enable_sni;
        config.alpn_protocols = self.protocols;
        if !self.resume {
            config.resumption = Resumption::disabled();
        }
        config
    }
}
