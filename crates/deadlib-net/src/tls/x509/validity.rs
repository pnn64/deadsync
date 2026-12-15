//! RFC 5280 validity and server certificate roles.
use super::{Certificate, Error, Reader};

fn pair(b: &[u8]) -> Result<u64, Error> {
    match *b {
        [a @ b'0'..=b'9', b @ b'0'..=b'9'] => Ok(u64::from((a - b'0') * 10 + (b - b'0'))),
        _ => Err(Error::Der),
    }
}

fn date(r: &mut Reader<'_>) -> Result<u64, Error> {
    let (year, rest) = if r.0.first() == Some(&23) {
        let s = r.take(23)?;
        if s.len() != 13 {
            return Err(Error::Der);
        }
        let y = pair(&s[..2])?;
        (if y >= 50 { 1900 + y } else { 2000 + y }, &s[2..])
    } else {
        let s = r.take(24)?;
        if s.len() != 15 {
            return Err(Error::Der);
        }
        (pair(&s[..2])? * 100 + pair(&s[2..4])?, &s[4..])
    };
    let month = pair(&rest[..2])?;
    let day = pair(&rest[2..4])?;
    let hour = pair(&rest[4..6])?;
    let min = pair(&rest[6..8])?;
    let sec = pair(&rest[8..10])?;
    if year < 1970
        || !(1..=12).contains(&month)
        || day == 0
        || hour > 23
        || min > 59
        || sec > 59
        || rest[10] != b'Z'
    {
        return Err(Error::Der);
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let max = match month {
        2 => 28 + u64::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if day > max {
        return Err(Error::Der);
    }
    let before = year - 1;
    let leap_days = before / 4 - before / 100 + before / 400 - 477;
    let start = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][month as usize - 1];
    let days = (year - 1970) * 365 + leap_days + start + u64::from(month > 2 && leap) + day - 1;
    Ok(((days * 24 + hour) * 60 + min) * 60 + sec)
}

impl Certificate<'_> {
    pub(super) fn check_role(&self, now: u64, depth: usize, position: usize) -> Result<(), Error> {
        let mut validity = Reader(self.validity);
        let start = date(&mut validity)?;
        let end = date(&mut validity)?;
        validity.end()?;
        if end < start {
            return Err(Error::InvalidValidity);
        }
        if now < start {
            return Err(Error::NotYetValid(start));
        }
        if now > end {
            return Err(Error::Expired(end));
        }

        let mut basic = Reader(self.extensions.basic.unwrap_or_default());
        let ca = if basic.0.first() == Some(&1) {
            match basic.take(1)? {
                [255] => true,
                [0] => false,
                _ => return Err(Error::Der),
            }
        } else {
            false
        };
        let limit = if basic.0.is_empty() {
            255
        } else {
            match basic.only(2)? {
                [n @ 0..=127] | [0, n @ 128..=255] => *n,
                _ => return Err(Error::Der),
            }
        };
        if ca != (depth != 0) {
            return Err(if ca { Error::CaAsLeaf } else { Error::LeafAsCa });
        }
        if ca && depth - 1 > usize::from(limit) {
            return Err(Error::PathLength);
        }

        // WebPKI's default TLS policy checks serverAuth on each non-root
        // certificate if EKU is present. It ignores the keyUsage bit string.
        if let Some(ids) = self.extensions.extended_usage {
            if ids.is_empty() {
                return Err(Error::EmptyUsage);
            }
            let mut list = Reader(ids);
            while !list.0.is_empty() {
                if list.take(6)? == [43, 6, 1, 5, 5, 7, 3, 1] {
                    return Ok(());
                }
            }
            return Err(Error::Usage(position));
        }
        Ok(())
    }
}

/// Preserve the original ordering and duplicates for the caller's error.
/// Copy only the final rejected extension, never a discarded issuer's list.
#[derive(Debug)]
pub(crate) struct Purposes(Box<[u8]>);

impl Purposes {
    #[cold]
    pub(crate) fn from_chain(
        leaf: &Certificate<'_>,
        intermediates: &[&[u8]],
        position: usize,
    ) -> Option<Self> {
        let ids = if position == 0 {
            leaf.extensions.extended_usage?
        } else {
            Certificate::parse(intermediates.get(position - 1)?)
                .ok()?
                .extensions
                .extended_usage?
        };
        Some(Self(ids.into()))
    }
}

impl std::fmt::Display for Purposes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut ids = Reader(&self.0);
        let mut first = true;
        while !ids.0.is_empty() {
            let id = ids.take(6).map_err(|_| std::fmt::Error)?;
            if !first {
                f.write_str(", ")?;
            }
            first = false;
            if id == [43, 6, 1, 5, 5, 7, 3, 2] {
                f.write_str("client authentication")?;
                continue;
            }
            // Match the pinned WebPKI 0.103.17 diagnostic for multi-byte
            // components (eight-bit shifts). Authorization above compares
            // the actual encoded serverAuth identifier and never uses this.
            let mut number = 0usize;
            let mut initial = true;
            for &byte in id {
                number = (number << 8) | usize::from(byte & 127);
                if byte & 128 != 0 {
                    continue;
                }
                if initial {
                    let root = (number / 40).min(2);
                    write!(f, "{root}, {}", number - root * 40)?;
                    initial = false;
                } else {
                    write!(f, ", {number}")?;
                }
                number = 0;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn utc_boundaries() {
    for (s, expected) in [
        (&b"\x17\x0d700101000000Z"[..], 0),
        (b"\x17\x0d000229120000Z", 951825600),
        (b"\x17\x0d491231235959Z", 2524607999),
        (b"\x18\x0f20500101000000Z", 2524608000),
        (b"\x18\x0f99991231235959Z", 253402300799),
    ] {
        assert_eq!(date(&mut Reader(s)), Ok(expected));
    }
    for s in [
        &b"\x17\x0d691231235959Z"[..],
        b"\x17\x0d500101000000Z",
        b"\x18\x0f21000229000000Z",
        b"\x17\x0d991231235960Z",
        b"\x17\x0d001231235959z",
        b"\x17\x0d000431000000Z",
        b"\x17\x0d0001012a0000Z",
        b"\x18\x010",
    ] {
        assert_eq!(date(&mut Reader(s)), Err(Error::Der));
    }
}
