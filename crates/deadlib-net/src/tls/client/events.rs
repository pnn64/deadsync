//! Preserve the existing client handshake log filter and public diagnostics.
//! Only format public negotiation metadata, never traffic keys or ticket bytes.
use deadlib_log::{Level, debug, level_enabled};
use std::{
    fmt::{self, Write},
    net::IpAddr,
};

const TARGET: &str = "rustls::client::hs";

pub(super) fn session(host: &str, cached: bool) {
    if !level_enabled(Level::Debug) {
        return;
    }
    if cached {
        debug!(target: TARGET, "Resuming session");
        return;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            debug!(target: TARGET, "No cached session for IpAddress(V4(Ipv4Addr({:?})))", ip.octets())
        }
        Ok(IpAddr::V6(ip)) => {
            debug!(target: TARGET, "No cached session for IpAddress(V6(Ipv6Addr({:?})))", ip.octets())
        }
        Err(_) => debug!(target: TARGET, "No cached session for DnsName({host:?})"),
    }
    debug!(target: TARGET, "Not resuming any session");
}

pub(super) fn suite(id: u16) {
    if !level_enabled(Level::Debug) {
        return;
    }
    let name = match id {
        0x1301 => "TLS13_AES_128_GCM_SHA256",
        0x1302 => "TLS13_AES_256_GCM_SHA384",
        0x1303 => "TLS13_CHACHA20_POLY1305_SHA256",
        0xc02b => "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256",
        0xc02c => "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384",
        0xc02f => "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256",
        0xc030 => "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384",
        0xcca8 => "TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256",
        0xcca9 => "TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256",
        _ => return,
    };
    debug!(target: TARGET, "Using ciphersuite {name}");
}

struct Protocol<'a>(&'a [u8]);

impl fmt::Debug for Protocol<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("b\"")?;
        for &byte in self.0 {
            match byte {
                0 => f.write_str("\\0")?,
                b'\'' => f.write_char('\'')?,
                b => write!(f, "{}", std::ascii::escape_default(b))?,
            }
        }
        f.write_char('"')
    }
}

pub(super) fn alpn(protocol: Option<&[u8]>) {
    debug!(target: TARGET, "ALPN protocol is {:?}", protocol.map(Protocol));
}
