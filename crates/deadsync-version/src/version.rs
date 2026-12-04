use core::cmp::Ordering;
use core::fmt::{self, Write};
use core::hash::{Hash, Hasher};
use core::str::FromStr;
use deadlib_text::Decimal;

/// A release version with numeric components, prerelease, and build metadata.
#[derive(Clone)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    suffix: Suffix,
}

const INLINE_SUFFIX: usize = 22;

#[derive(Clone)]
enum Suffix {
    Empty,
    Inline {
        bytes: [u8; INLINE_SUFFIX],
        len: u8,
        pre_end: u8,
    },
    Owned {
        text: Box<str>,
        pre_end: usize,
    },
    Static {
        text: &'static str,
        pre_end: usize,
    },
}

impl Suffix {
    #[inline]
    fn text(&self) -> (&str, usize) {
        match self {
            Self::Empty => ("", 0),
            Self::Inline {
                bytes,
                len,
                pre_end,
            } => {
                // SAFETY: from_parts copies complete, validated ASCII suffixes.
                let text = unsafe { str::from_utf8_unchecked(&bytes[..usize::from(*len)]) };
                (text, usize::from(*pre_end))
            }
            Self::Owned { text, pre_end } => (text, *pre_end),
            Self::Static { text, pre_end } => (text, *pre_end),
        }
    }
}

impl Version {
    #[inline]
    #[must_use]
    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
            suffix: Suffix::Empty,
        }
    }

    #[inline]
    pub fn parse(text: &str) -> Result<Self, InvalidVersion> {
        Parts::parse(text)
            .map(Self::from_parts)
            .ok_or(InvalidVersion)
    }

    pub fn prerelease(&self) -> &str {
        let (text, pre_end) = self.suffix.text();
        prerelease(text, pre_end)
    }

    pub fn build_metadata(&self) -> &str {
        let (text, pre_end) = self.suffix.text();
        build_metadata(text, pre_end)
    }

    #[inline]
    pub(crate) fn from_parts(parts: Parts<'_>) -> Self {
        let [major, minor, patch] = parts.numbers;
        if parts.suffix.is_empty() {
            return Self::new(major, minor, patch);
        }
        let suffix = if parts.suffix.len() <= INLINE_SUFFIX {
            let mut bytes = [0; INLINE_SUFFIX];
            bytes[..parts.suffix.len()].copy_from_slice(parts.suffix.as_bytes());
            Suffix::Inline {
                bytes,
                len: parts.suffix.len() as u8,
                pre_end: parts.pre_end as u8,
            }
        } else {
            Suffix::Owned {
                text: parts.suffix.into(),
                pre_end: parts.pre_end,
            }
        };
        Self {
            major,
            minor,
            patch,
            suffix,
        }
    }

    pub(crate) const fn from_package(text: &'static str) -> Self {
        let Some(parts) = Parts::parse(text) else {
            panic!("CARGO_PKG_VERSION is not valid semver; check Cargo.toml");
        };
        let [major, minor, patch] = parts.numbers;
        if parts.suffix.is_empty() {
            Self::new(major, minor, patch)
        } else {
            Self {
                major,
                minor,
                patch,
                suffix: Suffix::Static {
                    text: parts.suffix,
                    pre_end: parts.pre_end,
                },
            }
        }
    }

    #[inline]
    fn numbers(&self) -> (u64, u64, u64) {
        (self.major, self.minor, self.patch)
    }
}

/// The input was not a complete semantic version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidVersion;

impl fmt::Display for InvalidVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid semantic version")
    }
}

impl core::error::Error for InvalidVersion {}

impl FromStr for Version {
    type Err = InvalidVersion;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

impl PartialEq for Version {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        if core::ptr::eq(self, other) {
            return true;
        }
        if self.patch != other.patch || self.minor != other.minor || self.major != other.major {
            return false;
        }
        match (&self.suffix, &other.suffix) {
            (Suffix::Empty, Suffix::Empty) => true,
            (Suffix::Empty, _) | (_, Suffix::Empty) => false,
            (Suffix::Inline { bytes: a, .. }, Suffix::Inline { bytes: b, .. }) => a == b,
            (a, b) => a.text().0 == b.text().0,
        }
    }
}

impl Eq for Version {}

impl Hash for Version {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.numbers().hash(state);
        self.prerelease().hash(state);
        self.build_metadata().hash(state);
    }
}

impl PartialOrd for Version {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        if self.major != other.major {
            return self.major.cmp(&other.major);
        }
        if self.minor != other.minor {
            return self.minor.cmp(&other.minor);
        }
        if self.patch != other.patch {
            return self.patch.cmp(&other.patch);
        }
        if matches!(self.suffix, Suffix::Empty) && matches!(other.suffix, Suffix::Empty) {
            Ordering::Equal
        } else {
            compare_suffix(&self.suffix, &other.suffix)
        }
    }
}

#[inline]
fn prerelease(text: &str, pre_end: usize) -> &str {
    &text[usize::from(pre_end != 0)..pre_end]
}

#[inline]
fn build_metadata(text: &str, pre_end: usize) -> &str {
    &text[pre_end + usize::from(pre_end != text.len())..]
}

#[inline(never)]
fn compare_suffix(left: &Suffix, right: &Suffix) -> Ordering {
    let (a, a_end) = left.text();
    let (b, b_end) = right.text();
    // A stable version sorts above a prerelease with the same numeric core.
    if (a_end == 0) != (b_end == 0) {
        return (a_end == 0).cmp(&(b_end == 0));
    }
    if a_end != 0 {
        let order = compare_identifiers::<false>(
            prerelease(a, a_end).as_bytes(),
            prerelease(b, b_end).as_bytes(),
        );
        if order != Ordering::Equal {
            return order;
        }
    }
    // The updater uses total order, including build metadata.
    compare_identifiers::<true>(
        build_metadata(a, a_end).as_bytes(),
        build_metadata(b, b_end).as_bytes(),
    )
}

#[inline]
fn next_identifier(bytes: &[u8]) -> (&[u8], &[u8]) {
    if let Some(end) = bytes.iter().position(|&byte| byte == b'.') {
        (&bytes[..end], &bytes[end + 1..])
    } else {
        (bytes, &[])
    }
}

#[inline]
fn compare_identifiers<const BUILD: bool>(mut left: &[u8], mut right: &[u8]) -> Ordering {
    while !left.is_empty() && !right.is_empty() {
        let (a, rest_left) = next_identifier(left);
        let (b, rest_right) = next_identifier(right);
        if a == b {
            left = rest_left;
            right = rest_right;
            continue;
        }
        return match (
            a.iter().all(u8::is_ascii_digit),
            b.iter().all(u8::is_ascii_digit),
        ) {
            (true, true) if BUILD => {
                let a_value = trim_zeroes(a);
                let b_value = trim_zeroes(b);
                a_value
                    .len()
                    .cmp(&b_value.len())
                    .then_with(|| a_value.cmp(b_value))
                    .then_with(|| a.len().cmp(&b.len()))
            }
            (true, true) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => a.cmp(b),
        };
    }
    left.len().cmp(&right.len())
}

#[inline]
fn trim_zeroes(mut bytes: &[u8]) -> &[u8] {
    while let [b'0', rest @ ..] = bytes {
        bytes = rest;
    }
    bytes
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The numeric core is at most three 20-digit values plus two dots.
        let mut bytes = [0; 62];
        let mut end = 0;
        let mut decimal = Decimal::new();
        for value in [self.major, self.minor, self.patch] {
            if end != 0 {
                bytes[end] = b'.';
                end += 1;
            }
            let digits = decimal.unsigned(value).as_bytes();
            bytes[end..end + digits.len()].copy_from_slice(digits);
            end += digits.len();
        }
        // SAFETY: The written range contains only decimal digits and dots.
        let core = unsafe { str::from_utf8_unchecked(&bytes[..end]) };
        let (suffix, _) = self.suffix.text();
        let padding = formatter
            .width()
            .unwrap_or(0)
            .saturating_sub(core.len() + suffix.len());
        if padding == 0 {
            formatter.write_str(core)?;
            return if suffix.is_empty() {
                Ok(())
            } else {
                formatter.write_str(suffix)
            };
        }
        let before = match formatter.align().unwrap_or(fmt::Alignment::Left) {
            fmt::Alignment::Left => 0,
            fmt::Alignment::Right => padding,
            fmt::Alignment::Center => padding / 2,
        };
        let fill = formatter.fill();
        for _ in 0..before {
            formatter.write_char(fill)?;
        }
        formatter.write_str(core)?;
        formatter.write_str(suffix)?;
        for _ in before..padding {
            formatter.write_char(fill)?;
        }
        Ok(())
    }
}

impl fmt::Debug for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = formatter.debug_struct("Version");
        debug
            .field("major", &self.major)
            .field("minor", &self.minor)
            .field("patch", &self.patch);
        let (text, pre_end) = self.suffix.text();
        if pre_end != 0 {
            debug.field(
                "pre",
                &format_args!("Prerelease({:?})", prerelease(text, pre_end)),
            );
        }
        if pre_end != text.len() {
            debug.field(
                "build",
                &format_args!("BuildMetadata({:?})", build_metadata(text, pre_end)),
            );
        }
        debug.finish()
    }
}

pub(crate) struct Parts<'a> {
    numbers: [u64; 3],
    suffix: &'a str,
    pre_end: usize,
}

impl<'a> Parts<'a> {
    #[inline]
    pub(crate) const fn parse(text: &'a str) -> Option<Self> {
        let Some((major, [b'.', minor @ ..])) = component(text.as_bytes()) else {
            return None;
        };
        let Some((minor, [b'.', patch @ ..])) = component(minor) else {
            return None;
        };
        let Some((patch, tail)) = component(patch) else {
            return None;
        };
        if tail.is_empty() {
            return Some(Self {
                numbers: [major, minor, patch],
                suffix: "",
                pre_end: 0,
            });
        }
        let Some(pre_end) = suffix_end(tail) else {
            return None;
        };
        let suffix = text.split_at(text.len() - tail.len()).1;
        Some(Self {
            numbers: [major, minor, patch],
            suffix,
            pre_end,
        })
    }
}

#[inline]
const fn component(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let Some((&first, mut rest)) = bytes.split_first() else {
        return None;
    };
    let first = first.wrapping_sub(b'0');
    if first > 9 {
        return None;
    }
    let mut value = first as u64;
    let mut digits = 1;
    while let Some((&byte, tail)) = rest.split_first() {
        let digit = byte.wrapping_sub(b'0');
        if digit > 9 {
            break;
        }
        if first == 0 || digits == 20 {
            return None;
        }
        // Nineteen decimal digits fit in u64. Only the twentieth needs checking.
        if digits == 19 && value > (u64::MAX - digit as u64) / 10 {
            return None;
        }
        value = value * 10 + digit as u64;
        digits += 1;
        rest = tail;
    }
    Some((value, rest))
}

const fn suffix_end(bytes: &[u8]) -> Option<usize> {
    let [prefix, rest @ ..] = bytes else {
        return None;
    };
    if *prefix != b'-' && *prefix != b'+' {
        return None;
    }
    let mut prerelease = *prefix == b'-';
    let mut pre_end = 0;
    let mut start = 0;
    let mut numeric = true;
    let mut i = 0;
    while i <= rest.len() {
        let byte = if i == rest.len() { b'.' } else { rest[i] };
        match byte {
            b'0'..=b'9' => {}
            b'a'..=b'z' | b'A'..=b'Z' | b'-' => numeric = false,
            b'.' | b'+' => {
                if i == start || (prerelease && numeric && i - start > 1 && rest[start] == b'0') {
                    return None;
                }
                if i == rest.len() {
                    return Some(if prerelease { bytes.len() } else { pre_end });
                }
                if byte == b'+' {
                    if !prerelease {
                        return None;
                    }
                    prerelease = false;
                    pre_end = i + 1;
                }
                start = i + 1;
                numeric = true;
            }
            _ => return None,
        }
        i += 1;
    }
    None
}
