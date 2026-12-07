//! Version utilities for the running build and for parsing GitHub release
//! tags such as `v0.3.871`.
//!
//! Centralised so the in-app updater (and any other consumer) does not have
//! to duplicate the leading-`v` strip or the comparison rules.

mod version;

use version::Parts;
pub use version::{InvalidVersion, Version};

const PACKAGE_VERSION: Version = Version::from_package(env!("CARGO_PKG_VERSION"));
const OVERRIDE_NAME: &str = "DEADSYNC_VERSION_OVERRIDE";

/// Parse the build's [`CARGO_PKG_VERSION`] into a [`Version`].
///
/// Honours the `DEADSYNC_VERSION_OVERRIDE` environment variable so e2e
/// tests can rebuild the binary once and pretend to be an older version.
/// The override is read fresh on every call (cheap, no caching) so tests
/// can flip it between scenarios within a single process.  Invalid override
/// values are ignored with a warning to avoid surprising production users
/// who happen to set the variable.
///
#[inline]
#[must_use]
pub fn current() -> Version {
    with_version_override(|_, parts| Version::from_parts(parts)).unwrap_or(PACKAGE_VERSION)
}

#[inline]
fn with_version_override<T>(valid: impl FnOnce(&str, Parts<'_>) -> T) -> Option<T> {
    with_override_text(|raw| {
        let trimmed = trim_tag(raw);
        if trimmed.is_empty() {
            return None;
        }
        let text = trimmed.strip_prefix('v').unwrap_or(trimmed);
        if let Some(parts) = Parts::parse(text) {
            // Valid numeric components are already in their canonical decimal form.
            Some(valid(text, parts))
        } else {
            deadlib_log::warn!("DEADSYNC_VERSION_OVERRIDE={raw:?} is not valid semver; ignoring");
            None
        }
    })
}

#[cfg(not(windows))]
#[inline]
fn with_override_text<T>(read: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    read(&std::env::var(OVERRIDE_NAME).ok()?)
}

#[cfg(windows)]
#[inline]
fn with_override_text<T>(read: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetEnvironmentVariableW(name: *const u16, buffer: *mut u16, capacity: u32) -> u32;
    }

    const NAME: [u16; OVERRIDE_NAME.len() + 1] = {
        let mut wide = [0; OVERRIDE_NAME.len() + 1];
        let mut i = 0;
        while i < OVERRIDE_NAME.len() {
            wide[i] = OVERRIDE_NAME.as_bytes()[i] as u16;
            i += 1;
        }
        wide
    };
    let mut buffer = [0_u16; 128];
    // SAFETY: NAME is terminated and the output has capacity writable UTF-16 units.
    let len =
        unsafe { GetEnvironmentVariableW(NAME.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) }
            as usize;
    if len == 0 {
        return None;
    }
    if len >= buffer.len() {
        return read(&std::env::var(OVERRIDE_NAME).ok()?);
    }
    let mut ascii = [0; 128];
    for (out, &unit) in ascii.iter_mut().zip(&buffer[..len]) {
        if unit > 127 {
            return read(&String::from_utf16(&buffer[..len]).ok()?);
        }
        *out = unit as u8;
    }
    // SAFETY: Each copied unit was checked to be ASCII.
    read(unsafe { str::from_utf8_unchecked(&ascii[..len]) })
}

#[inline]
fn trim_tag(text: &str) -> &str {
    let bytes = text.as_bytes();
    if let (Some(&first), Some(&last)) = (bytes.first(), bytes.last())
        && (b'!'..=b'~').contains(&first)
        && (b'!'..=b'~').contains(&last)
    {
        return text;
    }
    text.trim()
}

fn prefixed(prefix: &str, version: &str) -> String {
    let mut output = String::with_capacity(prefix.len() + version.len());
    output.push_str(prefix);
    output.push_str(version);
    output
}

#[inline(always)]
#[must_use]
pub const fn current_static() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// User-Agent product identifying this build in outgoing HTTP requests.
#[inline]
#[must_use]
pub fn user_agent() -> String {
    with_version_override(|text, _| prefixed("DeadSync/", text))
        .unwrap_or_else(|| concat!("DeadSync/", env!("CARGO_PKG_VERSION")).to_owned())
}

/// `format!("v{}", current())`.  Centralised so callers display the same
/// tag string the updater will compare against.
#[inline]
#[must_use]
pub fn current_tag() -> String {
    with_version_override(|text, _| prefixed("v", text))
        .unwrap_or_else(|| concat!("v", env!("CARGO_PKG_VERSION")).to_owned())
}

/// Parse a GitHub release tag such as `v0.3.871` (with or without the
/// leading `v`) into a [`Version`].  Returns `None` for tags that are not
/// valid semver, e.g. `latest`, `nightly-2026-04-29`.
#[inline]
#[must_use]
pub fn parse_release_tag(tag: &str) -> Option<Version> {
    let trimmed = trim_tag(tag);
    let stripped = trimmed.strip_prefix('v').unwrap_or(trimmed);
    Parts::parse(stripped).map(Version::from_parts)
}

/// Returns `true` when `latest` is strictly greater than `current` per
/// the updater's total version order, including build metadata.
#[inline]
#[must_use]
pub fn is_newer(latest: &Version, current: &Version) -> bool {
    latest > current
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_release_tag_strips_v_prefix() {
        let v = parse_release_tag("v0.3.871").expect("valid tag");
        assert_eq!(v, Version::new(0, 3, 871));
    }

    #[test]
    fn parse_release_tag_accepts_no_prefix() {
        let v = parse_release_tag("1.2.3").expect("valid tag");
        assert_eq!(v, Version::new(1, 2, 3));
    }

    #[test]
    fn parse_release_tag_trims_whitespace() {
        let v = parse_release_tag("  v0.3.871\n").expect("valid tag");
        assert_eq!(v, Version::new(0, 3, 871));
    }

    #[test]
    fn parse_release_tag_rejects_garbage() {
        assert!(parse_release_tag("master").is_none());
        assert!(parse_release_tag("nightly-2026-04-29").is_none());
        assert!(parse_release_tag("").is_none());
        assert!(parse_release_tag("v").is_none());
    }

    #[test]
    fn parse_release_tag_keeps_prerelease() {
        let v = parse_release_tag("v1.0.0-rc.1").expect("valid pre-release");
        assert_eq!(v.prerelease(), "rc.1");
    }

    #[test]
    fn is_newer_basic_ordering() {
        let a = Version::new(0, 3, 871);
        let b = Version::new(0, 3, 872);
        assert!(is_newer(&b, &a));
        assert!(!is_newer(&a, &b));
        assert!(!is_newer(&a, &a));
    }

    #[test]
    fn is_newer_respects_prerelease_precedence() {
        let stable = Version::parse("1.0.0").unwrap();
        let rc = Version::parse("1.0.0-rc.1").unwrap();
        // Per semver: 1.0.0 > 1.0.0-rc.1
        assert!(is_newer(&stable, &rc));
        assert!(!is_newer(&rc, &stable));
    }

    #[test]
    fn total_order_preserves_prerelease_and_build_tiebreaks() {
        let versions = [
            "1.2.3-2",
            "1.2.3-10",
            "1.2.3-alpha",
            "1.2.3-alpha.1",
            "1.2.3-rc.2",
            "1.2.3-rc.10",
            "1.2.3-rc.184467440737095516159",
            "1.2.3-rc.184467440737095516160",
            "1.2.3",
            "1.2.3+0",
            "1.2.3+00",
            "1.2.3+1",
            "1.2.3+01",
            "1.2.3+001",
            "1.2.3+2",
            "1.2.3+10",
            "1.2.3+10.0",
            "1.2.3+build",
        ]
        .map(|text| Version::parse(text).unwrap());
        for pair in versions.windows(2) {
            assert!(is_newer(&pair[1], &pair[0]), "{pair:?}");
        }
    }

    #[test]
    fn version_parser_and_display_preserve_boundary_values() {
        const TEXT: &str = "18446744073709551615.0.10-rc.a-long-release-identifier+007.0";
        const STATIC: Version = Version::from_package(TEXT);
        let version = Version::parse(TEXT).unwrap();
        assert_eq!(version, STATIC);
        assert_eq!(version.to_string(), TEXT);
        assert_eq!(version.prerelease(), "rc.a-long-release-identifier");
        assert_eq!(version.build_metadata(), "007.0");
        assert_eq!(format!("{:*>62}", version), format!("{:*>62}", TEXT));
        assert_eq!(format!("{version:.2}"), TEXT);
        assert_eq!(
            format!("{:?}", Version::parse("1.2.3-rc.1+007").unwrap()),
            "Version { major: 1, minor: 2, patch: 3, pre: Prerelease(\"rc.1\"), build: BuildMetadata(\"007\") }"
        );
        for text in [
            "18446744073709551616.0.0",
            "1.2.340282366920938463463374607431768211456",
            "1.2.3-rc.01",
            "1.2.3-rc.",
            "1.2.3+.",
            "1.2.3+0+1",
            "1.2.3-ä",
            " 1.2.3",
        ] {
            assert!(Version::parse(text).is_err(), "{text:?}");
        }
        assert!(Version::parse("1.2.3-01a+007").is_ok());
        assert!(parse_release_tag("\u{2003}v1.2.3\u{00a0}").is_some());
    }
}
