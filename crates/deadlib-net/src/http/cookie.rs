use super::uri::Endpoint;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct Cookie {
    pair: String,
    host: String,
    exact: bool,
    path: String,
    secure: bool,
    expires: Option<SystemTime>,
}

#[derive(Default)]
pub(super) struct Jar(Vec<Cookie>);

fn domain(host: &str, domain: &str) -> bool {
    host.eq_ignore_ascii_case(domain)
        || (host.len() > domain.len()
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
            && host[host.len() - domain.len()..].eq_ignore_ascii_case(domain)
            && host.parse::<std::net::IpAddr>().is_err())
}

impl Jar {
    pub fn store(&mut self, ep: Endpoint<'_>, value: &str) {
        let mut parts = value.split(';').map(str::trim);
        let pair = parts.next().unwrap();
        let Some((name, _)) = pair.split_once('=') else {
            return;
        };
        if name.is_empty() || !super::token(name.as_bytes()) {
            return;
        }
        let mut host = ep.host;
        let mut exact = true;
        let mut path = ep
            .path
            .split('?')
            .next()
            .unwrap()
            .rsplit_once('/')
            .map_or("/", |p| p.0);
        if path.is_empty() {
            path = "/";
        }
        let mut secure = false;
        let mut expires = None;
        let mut age = None;
        for part in parts {
            let (key, val) = part.split_once('=').unwrap_or((part, ""));
            let val = val.trim();
            if key.eq_ignore_ascii_case("secure") {
                secure = true;
            } else if key.eq_ignore_ascii_case("domain") && !val.is_empty() {
                host = val.trim_start_matches('.');
                if !domain(ep.host, host) {
                    return;
                }
                exact = false;
            } else if key.eq_ignore_ascii_case("path") && val.starts_with('/') {
                path = val;
            } else if key.eq_ignore_ascii_case("max-age") {
                age = val.parse::<i64>().ok();
            } else if key.eq_ignore_ascii_case("expires") {
                expires = date(val);
            }
        }
        let now = SystemTime::now();
        if let Some(seconds) = age {
            expires = now.checked_add(Duration::from_secs(seconds.max(0) as u64));
        }
        let old = self.0.iter().position(|c| {
            c.host.eq_ignore_ascii_case(host)
                && c.path == path
                && c.pair.split_once('=').unwrap().0 == name
        });
        if expires.is_some_and(|t| t <= now) {
            if let Some(index) = old {
                self.0.remove(index);
            }
            return;
        }
        let entry = Cookie {
            pair: pair.into(),
            host: host.into(),
            exact,
            path: path.into(),
            secure,
            expires,
        };
        if let Some(index) = old {
            self.0[index] = entry;
        } else {
            self.0.push(entry);
        }
    }

    pub fn append(&mut self, ep: Endpoint<'_>, out: &mut Vec<u8>) {
        if self.0.is_empty() {
            return;
        }
        let now = SystemTime::now();
        self.0.retain(|c| c.expires.is_none_or(|t| t > now));
        let path = ep.path.split('?').next().unwrap();
        let mut first = true;
        for c in &self.0 {
            if (c.secure && !ep.secure)
                || !(if c.exact {
                    ep.host.eq_ignore_ascii_case(&c.host)
                } else {
                    domain(ep.host, &c.host)
                })
            {
                continue;
            }
            if !path.strip_prefix(&c.path).is_some_and(|tail| {
                tail.is_empty() || tail.starts_with('/') || c.path.ends_with('/')
            }) {
                continue;
            }
            out.extend_from_slice(if first { b"cookie: " } else { b"; " });
            out.extend_from_slice(c.pair.as_bytes());
            first = false;
        }
        if !first {
            out.extend_from_slice(b"\r\n");
        }
    }
}

// RFC 6265 cookie dates also allow two-digit years and hyphen separators.
fn date(value: &str) -> Option<SystemTime> {
    let mut fields = value
        .split(|c: char| !c.is_ascii_alphanumeric() && c != ':')
        .filter(|v| !v.is_empty())
        .skip_while(|v| !v.as_bytes()[0].is_ascii_digit());
    let day = fields.next()?.parse::<u64>().ok()?;
    let month = fields.next()?;
    let m = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|v| month.eq_ignore_ascii_case(v))?;
    let mut year = fields.next()?.parse::<u64>().ok()?;
    if year < 70 {
        year += 2000;
    } else if year < 100 {
        year += 1900;
    }
    let mut clock = fields.next()?.split(':').map(|s| s.parse::<u64>().ok());
    let (h, min, s) = (clock.next()??, clock.next()??, clock.next()??);
    if year > 9999 || !(1..=31).contains(&day) || h > 23 || min > 59 || s > 59 {
        return None;
    }
    if year < 1970 {
        return Some(UNIX_EPOCH);
    }
    let leaps = |y: u64| y / 4 - y / 100 + y / 400;
    let days = (year - 1970) * 365 + leaps(if m > 1 { year } else { year - 1 }) - leaps(1969)
        + [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][m]
        + day
        - 1;
    UNIX_EPOCH.checked_add(Duration::from_secs(days * 86400 + h * 3600 + min * 60 + s))
}
