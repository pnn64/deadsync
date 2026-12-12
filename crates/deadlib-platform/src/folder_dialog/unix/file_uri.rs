//! Unix folder portal URIs. Keep path components escaped until after dot
//! removal so that a filename containing %2F cannot change which component
//! a following ".." removes.
use super::{DialogError, validate_path};
use std::{ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf};

const RELATIVE: &str = "relative URL without a base";
const REMOTE: &str = "Folder portal returned a non-local file URI";
const SUFFIX: &str = "Folder portal returned a URI with a query or fragment";
const IDNA: &str = "invalid international domain name";
const EMPTY: &str = "empty host";
const IPV4: &str = "invalid IPv4 address";
const IPV6: &str = "invalid IPv6 address";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Special,
    Other,
}

pub(super) fn path_from_uri(uri: &str) -> Result<PathBuf, DialogError> {
    // URL preprocessing trims C0 controls and spaces at both ends, but
    // removes only ASCII tab, LF and CR from the interior.
    let mut uri = uri.trim_matches(|c| c <= ' ');
    if !uri.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
        return Err(DialogError::new(RELATIVE));
    }
    // A portal normally returns file:///absolute/path. In this case the
    // path already has its root and no component stack is needed.
    if let Some(path) = uri.strip_prefix("file://")
        && path.starts_with('/')
        && !path.starts_with("//")
        && !path.bytes().enumerate().any(|(i, b)| match b {
            b'\\' | b'?' | b'#' | b'\t' | b'\n' | b'\r' | b'.' => true,
            b'%' => path.as_bytes()[i..]
                .get(..3)
                .is_some_and(|s| s.eq_ignore_ascii_case(b"%2e")),
            _ => false,
        })
    {
        let mut bytes = Vec::with_capacity(path.len() + 1);
        bytes.extend_from_slice(path.as_bytes());
        return finish(bytes);
    }
    let mut cleaned;
    let mut breaks = Vec::new();
    if uri.bytes().any(|b| matches!(b, b'\t' | b'\r' | b'\n')) {
        cleaned = String::with_capacity(uri.len());
        for c in uri.chars() {
            if !matches!(c, '\t' | '\n' | '\r') {
                cleaned.push(c);
            } else if cleaned.ends_with(':') && breaks.last() != Some(&cleaned.len()) {
                breaks.push(cleaned.len());
            }
        }
        uri = &cleaned;
    }
    let (path, kind) = local_path(uri).map_err(DialogError::new)?;
    let bytes = normalize_path(path, kind, &breaks, uri.len() - path.len());
    finish(bytes)
}

// The previous Unix conversion checked for a hierarchical path and a
// missing or localhost authority, including on schemes other than file.
fn local_path(uri: &str) -> Result<(&[u8], Kind), &'static str> {
    let (scheme, rest) = uri.split_once(':').ok_or(RELATIVE)?;
    if !scheme
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return Err(RELATIVE);
    }
    let file = scheme.eq_ignore_ascii_case("file");
    let special = file
        || ["http", "https", "ftp", "ws", "wss"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s));
    let end = rest
        .bytes()
        .position(|b| matches!(b, b'?' | b'#'))
        .unwrap_or(rest.len());
    let suffix = end != rest.len();
    let rest = &rest[..end];
    let slash = |b: u8| b == b'/' || (special && b == b'\\');
    let double = rest
        .as_bytes()
        .first_chunk::<2>()
        .is_some_and(|p| slash(p[0]) && slash(p[1]));
    let kind = if file {
        Kind::File
    } else if special {
        Kind::Special
    } else {
        Kind::Other
    };
    let (local, path) = if file && double {
        let input = &rest[2..];
        let (host, path) = split_authority(input, true);
        if drive(host.as_bytes()) {
            (true, input)
        } else {
            (host.is_empty() || local_host(host)?, path)
        }
    } else if (!file && special) || double {
        let input = if special {
            rest.trim_start_matches(['/', '\\'])
        } else {
            &rest[2..]
        };
        let (authority, path) = split_authority(input, special);
        (
            local_authority(authority, special, !path.is_empty() || suffix)?,
            path,
        )
    } else {
        (true, rest)
    };
    if suffix {
        return Err(SUFFIX);
    }
    if !local || (!special && !path.starts_with('/')) {
        return Err(REMOTE);
    }
    // With a file authority the first slash starts an empty component.
    // Keep it through dot and drive processing, then collapse root slashes.
    let path = path.as_bytes();
    Ok((
        if !(file && double) && path.first().is_some_and(|&b| slash(b)) {
            &path[1..]
        } else {
            path
        },
        kind,
    ))
}

fn split_authority(input: &str, special: bool) -> (&str, &str) {
    input.split_at(
        input
            .bytes()
            .position(|b| b == b'/' || (special && b == b'\\'))
            .unwrap_or(input.len()),
    )
}

fn drive(segment: &[u8]) -> bool {
    matches!(segment, [c, b':' | b'|'] if c.is_ascii_alphabetic())
}

fn normalize_path(path: &[u8], kind: Kind, breaks: &[usize], mut offset: usize) -> Vec<u8> {
    let special = kind != Kind::Other;
    // One allocation, including room for the root and a trailing drive slash.
    let mut out = Vec::with_capacity(path.len() + 2 + usize::from(!breaks.is_empty()));
    let mut parts = path
        .split(|&b| b == b'/' || (special && b == b'\\'))
        .peekable();
    while let Some(segment) = parts.next() {
        let start = offset;
        offset += segment.len() + 1;
        let dot = |s: &[u8]| s == b"." || s.eq_ignore_ascii_case(b"%2e");
        let parent = match segment {
            [b'.', tail @ ..] => dot(tail),
            [b'%', b'2', b'e' | b'E', tail @ ..] => dot(tail),
            _ => false,
        };
        if parent || dot(segment) {
            if parent
                && let Some(i) = out.iter().rposition(|&b| b == b'/')
                && !drive(out[i + 1..].split(|&b| b == b'\\').next().unwrap())
            {
                out.truncate(i);
            }
            if parts.peek().is_none() {
                out.push(b'/');
            }
            continue;
        }
        let first = kind == Kind::File && out.is_empty();
        let normalize = first && drive(segment);
        // A tab or line break immediately after the colon flushes the
        // drive prefix before the rest of the component is processed.
        let split_drive = first
            && segment.len() > 2
            && segment[0].is_ascii_alphabetic()
            && segment[1] == b':'
            && breaks.binary_search(&(start + 2)).is_ok();
        out.push(b'/');
        if split_drive {
            out.extend_from_slice(&segment[..2]);
            out.push(b'/');
            out.extend_from_slice(&segment[2..]);
        } else {
            out.extend_from_slice(segment);
        }
        if normalize {
            out[2] = b':';
        }
    }
    if kind == Kind::File && out.starts_with(b"//") {
        let skip = out.iter().take_while(|&&b| b == b'/').count() - 1;
        out.copy_within(skip.., 0);
        out.truncate(out.len() - skip);
    }
    out
}

fn finish(mut out: Vec<u8>) -> Result<PathBuf, DialogError> {
    unescape(&mut out);
    if out.len() > 2 && drive(&out[out.len() - 2..]) {
        out.push(b'/');
    }
    validate_path(PathBuf::from(OsString::from_vec(out)))
}

// Decode once. Broken escapes remain literal and decoded bytes need not
// be UTF-8. Never perform Unicode conversion on the selected Unix path.
fn unescape(bytes: &mut Vec<u8>) {
    let Some(mut src) = bytes.iter().position(|&b| b == b'%') else {
        return;
    };
    let mut dst = src;
    while src < bytes.len() {
        if bytes[src] == b'%'
            && src + 2 < bytes.len()
            && let Some(hi) = (bytes[src + 1] as char).to_digit(16)
            && let Some(lo) = (bytes[src + 2] as char).to_digit(16)
        {
            bytes[dst] = (hi * 16 + lo) as u8;
            src += 3;
        } else {
            bytes[dst] = bytes[src];
            src += 1;
        }
        dst += 1;
    }
    bytes.truncate(dst);
}

fn local_authority(authority: &str, special: bool, terminated: bool) -> Result<bool, &'static str> {
    let s = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let mut bracket = false;
    let at = s
        .bytes()
        .position(|b| match b {
            b'[' => {
                bracket = true;
                false
            }
            b']' => {
                bracket = false;
                false
            }
            b':' => !bracket,
            _ => false,
        })
        .unwrap_or(s.len());
    let (host, tail) = s.split_at(at);
    if host.is_empty()
        && (special
            || !tail.is_empty()
            || (!matches!(authority, "" | ":@") && (terminated || authority != "@")))
    {
        return Err(EMPTY);
    }
    let local = if special || host.starts_with('[') {
        local_host(host)?
    } else {
        if host.bytes().any(|b| b"\0 <>@[\\]^|".contains(&b)) {
            return Err("invalid domain character");
        }
        host.is_empty() || host == "localhost"
    };
    if let Some(port) = tail.strip_prefix(':')
        && !port.is_empty()
        && (!port.as_bytes()[0].is_ascii_digit() || port.parse::<u16>().is_err())
    {
        return Err("invalid port number");
    }
    Ok(local)
}

fn local_host(input: &str) -> Result<bool, &'static str> {
    if input.starts_with('[') {
        input.strip_suffix(']').ok_or(IPV6)?[1..]
            .parse::<std::net::Ipv6Addr>()
            .map_err(|_| IPV6)?;
        return Ok(false);
    }
    if input.eq_ignore_ascii_case("localhost") {
        return Ok(true);
    }
    let mut bytes;
    let host = if input.contains('%') {
        bytes = input.as_bytes().to_vec();
        unescape(&mut bytes);
        str::from_utf8(&bytes).map_err(|_| IDNA)?
    } else {
        input
    };
    let mapped;
    let host = if host.is_ascii() {
        host
    } else {
        mapped = map_host(host)?;
        &mapped
    };
    if host.is_empty() {
        return Err(EMPTY);
    }
    if host
        .bytes()
        .any(|b| b <= 32 || b == 127 || b"#%/:<>?@[\\]^|".contains(&b))
    {
        return Err(IDNA);
    }
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(true);
    }
    if host.split('.').any(|label| {
        label
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("xn--"))
            && (label.len() == 4 || label.ends_with('-'))
    }) {
        return Err(IDNA);
    }
    check_ipv4(host)?;
    Ok(false)
}

// Numeric final labels make the whole host subject to URL IPv4 parsing.
// Even a loopback address remains a non-local authority for file conversion.
fn check_ipv4(host: &str) -> Result<(), &'static str> {
    let host = host.strip_suffix('.').unwrap_or(host);
    let mut parts = host.rsplit('.');
    let last = parts.next().unwrap();
    if last.is_empty()
        || !(last.bytes().all(|c| c.is_ascii_digit())
            || (last.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("0x"))
                && last[2..].bytes().all(|c| c.is_ascii_hexdigit())))
    {
        return Ok(());
    }
    let number = |s: &str| {
        if !s.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return Err(IPV4);
        }
        let (digits, radix) = if s.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("0x")) {
            (&s[2..], 16)
        } else if s.starts_with('0') {
            (s, 8)
        } else {
            (s, 10)
        };
        if digits.is_empty() {
            return Ok(0);
        }
        if digits.starts_with('+') {
            return Err(IPV4);
        }
        u32::from_str_radix(digits, radix).map_err(|_| IPV4)
    };
    let tail = number(last)?;
    let mut max = u32::MAX;
    for part in parts {
        max >>= 8;
        if max == 0 || number(part)? > 255 {
            return Err(IPV4);
        }
    }
    if tail > max {
        return Err(IPV4);
    }
    Ok(())
}

// Only localhost can yield a path. Keep its compatibility spellings and
// ignored characters without materializing Punycode for remote domains.
// The reference runner checks local substitutions against the locked
// host parser across all Unicode scalar values.
fn map_host(host: &str) -> Result<String, &'static str> {
    let mut mapped = String::with_capacity(host.len());
    for c in host.chars() {
        match c as u32 {
            0xad
            | 0x34f
            | 0x115f..=0x1160
            | 0x17b4..=0x17b5
            | 0x180b..=0x180f
            | 0x200b
            | 0x2060..=0x2064
            | 0x206a..=0x206f
            | 0x3164
            | 0xfe00..=0xfe0f
            | 0xfeff
            | 0xffa0
            | 0x1bca0..=0x1bca3
            | 0x1d173..=0x1d17a
            | 0xe0100..=0xe01ef => continue,
            0x3002 | 0xff61 => mapped.push('.'),
            0xff01..=0xff5e => mapped.push((c as u32 - 0xfee0) as u8 as char),
            0x24b6..=0x24e9 => mapped.push((b'a' + ((c as u32 - 0x24b6) % 26) as u8) as char),
            0x1ccd6..=0x1ccef => mapped.push((b'a' + (c as u32 - 0x1ccd6) as u8) as char),
            0x1f130..=0x1f149 => mapped.push((b'a' + (c as u32 - 0x1f130) as u8) as char),
            0x1d455 | 0x1d4c4 | 0x1d506 | 0x1d50b | 0x1d53a | 0x1d53f | 0x1d4a3 | 0x1d4a7 => {
                return Err(IDNA);
            }
            0x1d400..=0x1d6a3 => mapped.push((b'a' + ((c as u32 - 0x1d400) % 26) as u8) as char),
            0xaa | 0x1d2c | 0x1d43 | 0x2090 => mapped.push('a'),
            0x1d9c | 0x2102 | 0x212d | 0x216d | 0x217d | 0xa7f2 | 0x1f12b => mapped.push('c'),
            0x2b0 | 0x1d34 | 0x2095 | 0x210b..=0x210e => mapped.push('h'),
            0x2e1 | 0x1d38 | 0x2097 | 0x2112..=0x2113 | 0x216c | 0x217c => mapped.push('l'),
            0xba | 0x1d3c | 0x1d52 | 0x2092 | 0x2134 => mapped.push('o'),
            0x17f | 0x2e2 | 0x209b | 0xa7f1 => mapped.push('s'),
            0x1d40 | 0x1d57 | 0x209c => mapped.push('t'),
            0x3388 => mapped.push_str("cal"),
            0xfb05..=0xfb06 => mapped.push_str("st"),
            0x200c..=0x200f | 0x202a..=0x202e | 0xfffd | 0xe000..=0xf8ff => return Err(IDNA),
            _ if !c.is_ascii() && (c.is_control() || c.is_whitespace()) => return Err(IDNA),
            _ => mapped.push(c),
        }
    }
    Ok(mapped)
}
