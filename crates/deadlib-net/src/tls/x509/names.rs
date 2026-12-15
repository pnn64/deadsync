//! Subject alternative names and inherited name constraints.
use super::{Certificate, Error, Reader};
use std::net::IpAddr;

const DNS: u8 = 0x82;
const IP: u8 = 0x87;
const DIRECTORY: u8 = 0xa4;

fn general<'a>(input: &mut Reader<'a>) -> Result<(u8, &'a [u8]), Error> {
    match input.0.first() {
        Some(&tag @ (0xa0 | 0x81 | DNS | 0xa3 | DIRECTORY | 0xa5 | 0x86 | IP | 0x88)) => {
            Ok((tag, input.take(tag)?))
        }
        _ => Err(Error::Der),
    }
}

#[path = "../dns.rs"]
mod dns;
use dns::labels;

fn san_valid(name: &[u8]) -> bool {
    if name.len() > 253 {
        return false;
    }
    match name.strip_prefix(b"*.") {
        Some(suffix) => suffix.contains(&b'.') && labels(suffix),
        None => labels(name),
    }
}

fn dns_matches(name: &[u8], host: &[u8]) -> bool {
    if let Some(suffix) = name.strip_prefix(b"*") {
        // The first label is nonempty. Excluded subtrees may start
        // with a dot, which does not itself stand for that label.
        return host
            .get(1..)
            .and_then(|rest| rest.iter().position(|&b| b == b'.'))
            .is_some_and(|i| suffix.eq_ignore_ascii_case(&host[i + 1..]));
    }
    name.eq_ignore_ascii_case(host)
}

fn valid_dns(host: &str) -> bool {
    host.len() <= 253 && labels(host.strip_suffix('.').unwrap_or(host).as_bytes())
}

pub(crate) fn server_name(host: &str) -> Result<Option<&str>, Error> {
    if host.parse::<IpAddr>().is_ok() {
        return Ok(None);
    }
    if !valid_dns(host) {
        return Err(Error::Name);
    }
    Ok(Some(host))
}

impl Certificate<'_> {
    // Match the name diagnostics exposed to callers of the HTTP transport.
    // Format only after verification fails.
    #[allow(dead_code)]
    pub(crate) fn name_error(&self, host: &str) -> String {
        use std::fmt::Write;
        let san = self.extensions.names.unwrap_or_default();
        let mut names = Reader(san);
        let mut shown = std::iter::from_fn(|| general(&mut names).ok())
            .filter(|&(kind, value)| match kind {
                DNS => san_valid(value),
                IP => matches!(value.len(), 4 | 16),
                _ => false,
            })
            .peekable();
        let mut text = String::with_capacity(160 + host.len() + san.len() * 2);
        write!(
            text,
            "invalid peer certificate: certificate not valid for name {host:?}; certificate "
        )
        .unwrap();
        if shown.peek().is_none() {
            text.push_str("is not valid for any names (according to its subjectAltName extension)");
            return text;
        }
        text.push_str("is only valid for ");
        let mut first = true;
        while let Some((kind, value)) = shown.next() {
            if !first {
                text.push_str(if shown.peek().is_none() { " or " } else { ", " });
            }
            first = false;
            if kind == DNS {
                write!(text, "DnsName({:?})", String::from_utf8_lossy(value)).unwrap();
            } else {
                let addr = if let Ok(octets) = <[u8; 4]>::try_from(value) {
                    IpAddr::from(octets)
                } else {
                    IpAddr::from(<[u8; 16]>::try_from(value).unwrap())
                };
                write!(text, "IpAddress({addr})").unwrap();
            }
        }
        text
    }

    pub fn check_name(&self, host: &str) -> Result<(), Error> {
        let ip = host.parse::<IpAddr>().ok();
        let dns = host.strip_suffix('.').unwrap_or(host).as_bytes();
        if ip.is_none() && !valid_dns(host) {
            return Err(Error::Name);
        }
        let mut names = Reader(self.extensions.names.unwrap_or_default());
        while !names.0.is_empty() {
            let (tag, value) = general(&mut names)?;
            let ok = match (tag, ip) {
                (DNS, None) => dns_matches(value, dns) && san_valid(value),
                (IP, Some(IpAddr::V4(addr))) => value == addr.octets(),
                (IP, Some(IpAddr::V6(addr))) => value == addr.octets(),
                _ => false,
            };
            if ok {
                return Ok(());
            }
        }
        Err(Error::Name)
    }
}

fn dns_subtree(name: &[u8], base: &[u8], exclude: bool) -> Result<bool, Error> {
    if !san_valid(name) {
        return Err(Error::Constraint);
    }
    if base.is_empty() {
        return Ok(true);
    }
    if base.len() > 253 || !labels(base.strip_prefix(b".").unwrap_or(base)) {
        return Err(Error::Constraint);
    }
    if name.len() > base.len() {
        let offset = name.len() - base.len();
        return Ok((base[0] == b'.' || name[offset - 1] == b'.')
            && name[offset..].eq_ignore_ascii_case(base));
    }
    // A permitted subtree must contain every possible wildcard match.
    // An excluded subtree rejects even a single possible overlap.
    Ok(if exclude {
        dns_matches(name, base)
    } else {
        name.eq_ignore_ascii_case(base)
    })
}

fn ip_subtree(name: &[u8], base: &[u8]) -> Result<bool, Error> {
    match (name.len(), base.len()) {
        (4, 8) | (16, 32) => (),
        (4, 32) | (16, 8) => return Ok(false),
        _ => return Err(Error::Constraint),
    }
    let (network, mask) = base.split_at(name.len());
    let mut partial = false;
    for ((&ip, &address), &m) in name.iter().zip(network).zip(mask) {
        if (partial && m != 0) || m.leading_ones() + m.trailing_zeros() != 8 {
            return Err(Error::Constraint);
        }
        partial = m != 255;
        if (ip ^ address) & m != 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) struct Constraints<'a> {
    permitted: &'a [u8],
    excluded: &'a [u8],
}
impl<'a> Constraints<'a> {
    pub(super) fn parse(input: &'a [u8]) -> Result<Self, Error> {
        let mut input = Reader(input);
        let permitted = if input.0.first() == Some(&0xa0) {
            input.take(0xa0)?
        } else {
            &[]
        };
        let excluded = if input.0.first() == Some(&0xa1) {
            input.take(0xa1)?
        } else {
            &[]
        };
        input.end()?;
        Ok(Self {
            permitted,
            excluded,
        })
    }

    pub(super) fn check(&self, cert: &Certificate<'_>, left: &mut usize) -> Result<(), Error> {
        let mut names = Reader(cert.extensions.names.unwrap_or_default());
        while !names.0.is_empty() {
            let (tag, name) = general(&mut names)?;
            self.check_one(tag, name, left)?;
        }
        // Every subject is a directoryName, even without a SAN.
        self.check_one(DIRECTORY, cert.subject, left)
    }

    fn check_one(&self, tag: u8, name: &[u8], left: &mut usize) -> Result<(), Error> {
        for (exclude, data) in [(false, self.permitted), (true, self.excluded)] {
            let mut list = Reader(data);
            let mut relevant = false;
            let mut found = false;
            while !list.0.is_empty() {
                *left = left.checked_sub(1).ok_or(Error::Budget)?;
                let mut tree = Reader(list.take(48)?);
                let (kind, base) = general(&mut tree)?;
                tree.end()?;
                if tag != kind {
                    continue;
                }
                relevant = true;
                let matches = match kind {
                    DNS => dns_subtree(name, base, exclude)?,
                    IP => ip_subtree(name, base)?,
                    // Unsupported name forms cannot satisfy constraints.
                    _ => return Err(Error::Constraint),
                };
                if matches && exclude {
                    return Err(Error::Constraint);
                }
                found |= matches;
            }
            if !exclude && relevant && !found {
                return Err(Error::Constraint);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dns_and_wildcards() {
        for n in [
            &b"*.test"[..],
            b"*.a.b.",
            b"a.-b.c",
            b"w*.a.b",
            b"a.b.123",
            b"a..b",
            b"\0.x.y",
            b"**.aa.bb",
            b"x.a-.b",
            b"",
        ] {
            assert!(!san_valid(n));
        }
        assert!(san_valid(b"*.A_b.example"));
        assert!(dns_matches(b"*.example.org", b"ABC.EXAMPLE.org"));
        assert!(!dns_matches(b"*.example.org", b"a.b.example.org"));
        assert!(!dns_matches(b"*.example.org", b"example.org"));
        assert_eq!(dns_subtree(b"*.a.test", b"b.a.test", false), Ok(false));
        assert_eq!(dns_subtree(b"*.a.test", b"foo.a.test", true), Ok(true));
        assert_eq!(dns_subtree(b"*.a.test", b".a.test", false), Ok(true));
        assert_eq!(dns_subtree(b"a.test", b".a.test", false), Ok(false));
        assert_eq!(dns_subtree(b"badtest", b"test", false), Ok(false));
        assert_eq!(dns_subtree(b"bad.test", b"", true), Ok(true));
        assert!(dns_subtree(b"a.test", b"*.test", false).is_err());
    }
    #[test]
    fn ip_masks() {
        let ip = [10, 1, 2, 3];
        assert_eq!(ip_subtree(&ip, &[10, 0, 0, 0, 255, 128, 0, 0]), Ok(true));
        assert_eq!(ip_subtree(&ip, &[10, 2, 0, 0, 255, 255, 0, 0]), Ok(false));
        assert_eq!(ip_subtree(&ip, &[0; 32]), Ok(false));
        assert!(ip_subtree(&ip, &[10, 0, 0, 0, 255, 128, 1, 0]).is_err());
        assert!(ip_subtree(&ip, &[10, 0, 0, 0, 255, 129, 0, 0]).is_err());
        assert!(ip_subtree(&ip, &[0; 4]).is_err());
    }
}
