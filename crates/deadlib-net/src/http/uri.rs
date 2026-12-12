use super::Error;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Endpoint<'a> {
    pub authority: &'a str,
    pub host: &'a str,
    pub port: u16,
    pub secure: bool,
    pub path: &'a str,
}

impl<'a> Endpoint<'a> {
    pub fn parse(url: &'a str, websocket: bool) -> Result<Self, Error> {
        let invalid = Error::Protocol("HTTP format error: invalid URI");
        let url = url.split('#').next().unwrap();
        if url.bytes().any(|b| b <= 32 || b == 127) {
            return Err(invalid);
        }
        let Some((scheme, rest)) = url.split_once("://") else {
            return Err(invalid);
        };
        let (plain, tls) = if websocket {
            ("ws", "wss")
        } else {
            ("http", "https")
        };
        let secure = scheme.eq_ignore_ascii_case(tls);
        if !secure && !scheme.eq_ignore_ascii_case(plain) {
            return Err(Error::Protocol("URL error: URL scheme not supported"));
        }
        let (authority, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        let (host, suffix) = if let Some(ip) = authority.strip_prefix('[') {
            let Some((host, tail)) = ip.split_once(']') else {
                return Err(invalid);
            };
            if host.parse::<std::net::Ipv6Addr>().is_err() {
                return Err(invalid);
            }
            (host, tail)
        } else {
            let (host, tail) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
            if !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            {
                return Err(invalid);
            }
            (host, tail)
        };
        if host.is_empty() {
            return Err(Error::Protocol("URL error: No host name in the URL"));
        }
        let port = if suffix.is_empty() {
            if secure { 443 } else { 80 }
        } else {
            suffix
                .strip_prefix(':')
                .and_then(|n| n.parse().ok())
                .ok_or(invalid)?
        };
        Ok(Self {
            authority,
            host,
            port,
            secure,
            path: if path.is_empty() { "/" } else { path },
        })
    }

    pub fn redirect(&self, location: &str) -> Result<String, Error> {
        if location
            .split_once("://")
            .is_some_and(|(scheme, _)| scheme.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return Ok(location.to_owned());
        }
        let scheme = if self.secure { "https" } else { "http" };
        if location.starts_with("//") {
            return Ok(format!("{scheme}:{location}"));
        }
        let mut result =
            String::with_capacity(self.authority.len() + self.path.len() + location.len() + 10);
        result.push_str(scheme);
        result.push_str("://");
        result.push_str(self.authority);
        if location.starts_with('/') {
            result.push_str(location);
        } else {
            let root = result.len();
            let path = self.path.split('?').next().unwrap();
            result.push_str(path.rsplit_once('/').map_or("", |p| p.0));
            for part in location.split('/') {
                match part {
                    "." => {}
                    ".." => {
                        let last = result[root..]
                            .rfind('/')
                            .ok_or(Error::Protocol("redirect failed"))?;
                        result.truncate(root + last);
                    }
                    _ => {
                        result.push('/');
                        result.push_str(part);
                    }
                }
            }
        }
        Ok(result)
    }
}

pub(super) fn encode(out: &mut String, s: &str, form: bool) {
    const HEX: &[u8] = b"0123456789ABCDEF";
    for b in s.bytes() {
        match b {
            b'0'..=b'9'
            | b'a'..=b'z'
            | b'A'..=b'Z'
            | b'!'
            | b'('
            | b')'
            | b'*'
            | b'-'
            | b'.'
            | b'_'
            | b'~' => out.push(b as char),
            b' ' if form => out.push('+'),
            _ => {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 15) as usize] as char);
            }
        }
    }
}
