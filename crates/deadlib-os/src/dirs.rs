//! Native per-application directories. Only the three roots consumed by
//! DeadSync are resolved. Namespace and XDG rules follow directories 6
//! (LICENSE-directories-MIT); the Rust standard library handles Unix home
//! lookup, including the password-database fallback.

use std::path::PathBuf;

#[cfg(any(not(windows), test))]
use std::{borrow::Cow, path::Path};

/// Filesystem namespace supplied by the application, interpreted using host conventions.
#[derive(Clone, Copy)]
pub struct AppIdentity<'a> {
    pub qualifier: &'a str,
    pub organization: &'a str,
    pub application: &'a str,
}

/// Standard OS locations, without portable-mode or application layout policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeDirs {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub config_dir: PathBuf,
}

/// Discover native roots for the supplied application identity.
#[cfg(windows)]
pub fn native_dirs(identity: AppIdentity<'_>) -> Option<NativeDirs> {
    use crate::win32::shell_path::{ComTaskAllocator, local_app_data, roaming_app_data};

    let allocator = ComTaskAllocator::new().ok()?;
    let project = PathBuf::from_iter([identity.organization, identity.application]);
    let mut local = local_app_data(&allocator)?;
    let mut roaming = roaming_app_data(&allocator)?;
    // Reuse the owned paths returned by the shell instead of cloning each
    // root once for the project and again for the directory suffix.
    local.reserve(project.as_os_str().len() + 7);
    local.push(&project);
    local.push("cache");
    roaming.reserve(project.as_os_str().len() + 8);
    roaming.push(&project);
    let data_dir = roaming.join("data");
    roaming.push("config");
    Some(NativeDirs {
        data_dir,
        cache_dir: local,
        config_dir: roaming,
    })
}

#[cfg(not(windows))]
fn home_dir() -> Option<PathBuf> {
    // On supported Unix hosts this uses HOME or getpwuid_r, as dirs-sys did.
    // Reject an empty passwd home too: std regards that as valid but dirs-sys
    // did not. Relative, nonempty HOME paths are deliberately not rejected.
    std::env::home_dir().filter(|p| !p.as_os_str().is_empty())
}

/// Discover native roots for the supplied application identity.
#[cfg(target_os = "macos")]
pub fn native_dirs(identity: AppIdentity<'_>) -> Option<NativeDirs> {
    Some(apple_dirs_at_home(&home_dir()?, identity))
}

/// Discover native roots for the supplied application identity.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn native_dirs(identity: AppIdentity<'_>) -> Option<NativeDirs> {
    let home = home_dir()?;
    let project = xdg_project(identity.application);
    let project = Path::new(project.as_ref());
    Some(NativeDirs {
        cache_dir: xdg_root(&home, "XDG_CACHE_HOME", ".cache", project),
        config_dir: xdg_root(&home, "XDG_CONFIG_HOME", ".config", project),
        data_dir: xdg_root(&home, "XDG_DATA_HOME", ".local/share", project),
    })
}

#[cfg(any(not(any(windows, target_os = "macos")), test))]
#[inline]
fn xdg_whitespace(byte: u8) -> bool {
    // `split_whitespace` includes vertical tab; is_ascii_whitespace alone
    // would omit it. These are exactly Unicode's ASCII whitespace values.
    byte == b' ' || (b'\t'..=b'\r').contains(&byte)
}

#[cfg(any(not(any(windows, target_os = "macos")), test))]
fn xdg_project(application: &str) -> Cow<'_, str> {
    // The normal application name is already lowercase ASCII. Borrow it.
    if application.is_ascii() {
        if !application
            .bytes()
            .any(|b| b.is_ascii_uppercase() || xdg_whitespace(b))
        {
            return Cow::Borrowed(application);
        }
        let mut out = String::with_capacity(application.len());
        for byte in application.bytes() {
            if !xdg_whitespace(byte) {
                out.push(char::from(byte.to_ascii_lowercase()));
            }
        }
        return Cow::Owned(out);
    }
    // Use whole-word lowercasing, not independent char lowercasing: Unicode
    // contextual mappings (e.g. Greek final sigma) must remain identical.
    let mut out = String::with_capacity(application.len());
    for part in application.split_whitespace() {
        out.push_str(&part.to_lowercase());
    }
    Cow::Owned(out)
}

#[cfg(any(not(windows), test))]
fn join_project(home: &Path, subdir: &str, project: &Path) -> PathBuf {
    // One allocation, with exactly PathBuf::join's push semantics, including
    // empty components, absolute project paths, and non-Unicode home paths.
    let mut result = PathBuf::with_capacity(
        home.as_os_str().len() + subdir.len() + project.as_os_str().len() + 2,
    );
    result.push(home);
    result.push(subdir);
    result.push(project);
    result
}

#[cfg(not(any(windows, target_os = "macos")))]
fn xdg_root(home: &Path, variable: &str, fallback: &str, project: &Path) -> PathBuf {
    xdg_root_with(home, std::env::var_os(variable), fallback, project)
}

#[cfg(any(not(any(windows, target_os = "macos")), test))]
#[inline]
fn xdg_root_with(
    home: &Path,
    override_root: Option<std::ffi::OsString>,
    fallback: &str,
    project: &Path,
) -> PathBuf {
    if let Some(root) = override_root {
        let mut root = PathBuf::from(root);
        if root.is_absolute() {
            root.reserve(project.as_os_str().len() + 1);
            root.push(project);
            return root;
        }
    }
    join_project(home, fallback, project)
}

#[cfg(any(target_os = "macos", test))]
fn apple_project(identity: AppIdentity<'_>) -> Cow<'_, str> {
    let parts = [
        (identity.qualifier, false),
        (identity.organization, true),
        (identity.application, true),
    ];
    let mut nonempty = parts.into_iter().filter(|(part, _)| !part.is_empty());
    let Some((first, replace_first)) = nonempty.next() else {
        return Cow::Borrowed("");
    };
    let Some((second, replace_second)) = nonempty.next() else {
        return if replace_first && first.as_bytes().contains(&b' ') {
            Cow::Owned(first.replace(' ', "-"))
        } else {
            Cow::Borrowed(first)
        };
    };
    let mut result = String::with_capacity(
        identity.qualifier.len() + identity.organization.len() + identity.application.len() + 2,
    );
    fn append(result: &mut String, part: &str, replace: bool) {
        if replace {
            let mut chunks = part.split(' ');
            result.push_str(chunks.next().unwrap());
            for chunk in chunks {
                result.push('-');
                result.push_str(chunk);
            }
        } else {
            result.push_str(part);
        }
    }
    append(&mut result, first, replace_first);
    result.push('.');
    append(&mut result, second, replace_second);
    for (part, replace) in nonempty {
        result.push('.');
        append(&mut result, part, replace);
    }
    Cow::Owned(result)
}

#[cfg(any(target_os = "macos", test))]
fn apple_dirs_at_home(home: &Path, identity: AppIdentity<'_>) -> NativeDirs {
    let project = apple_project(identity);
    let project = Path::new(project.as_ref());
    let data_dir = join_project(home, "Library/Application Support", project);
    NativeDirs {
        config_dir: data_dir.clone(),
        data_dir,
        cache_dir: join_project(home, "Library/Caches", project),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_known_folders_resolve_with_the_native_abi() {
        let dirs = native_dirs(AppIdentity {
            qualifier: "ignored",
            organization: "Example Org",
            application: "App With Spaces",
        })
        .expect("the current user's AppData folders are available");
        assert!(dirs.data_dir.is_absolute());
        assert!(dirs.config_dir.is_absolute());
        assert!(dirs.cache_dir.is_absolute());
        assert!(
            dirs.data_dir.ends_with(
                Path::new("Example Org")
                    .join("App With Spaces")
                    .join("data")
            )
        );
        assert_eq!(dirs.config_dir.parent(), dirs.data_dir.parent());
        assert!(
            dirs.cache_dir.ends_with(
                Path::new("Example Org")
                    .join("App With Spaces")
                    .join("cache")
            )
        );
    }

    fn xdg_reference(application: &str) -> String {
        application
            .split_whitespace()
            .map(str::to_lowercase)
            .collect()
    }

    #[test]
    fn xdg_namespace_preserves_ascii_and_unicode_word_casing() {
        assert!(matches!(xdg_project("deadsync"), Cow::Borrowed("deadsync")));
        for byte in 0..=127u8 {
            let name = format!("A{}Z", char::from(byte));
            assert_eq!(xdg_project(&name), xdg_reference(&name));
        }
        let alphabet = [
            'a', 'B', ' ', '\t', '\u{b}', '\u{a0}', '\u{2003}', 'Σ', 'Ο', 'ς', 'İ', 'À', '\u{301}',
            '中', '🦀', '/', '-', '_', '\0',
        ];
        let mut state = 0x5940_b65c_f9ae_135cu64;
        for len in 0..128 {
            for _ in 0..32 {
                let name: String = (0..len)
                    .map(|_| {
                        state ^= state << 13;
                        state ^= state >> 7;
                        state ^= state << 17;
                        alphabet[(state as usize) % alphabet.len()]
                    })
                    .collect();
                assert_eq!(xdg_project(&name), xdg_reference(&name), "{name:?}");
            }
        }
    }

    #[test]
    fn apple_bundle_names_and_paths_match_reference() {
        let entries = [
            "",
            "deadsync",
            "Example Org",
            " A  B ",
            "a\tb",
            "ÉΣ\u{a0} X",
            "org.example",
            "/absolute",
            "../a",
            "\0",
        ];
        let home = std::env::temp_dir().join("a home");
        for qualifier in entries {
            for organization in entries {
                for application in entries {
                    let identity = AppIdentity {
                        qualifier,
                        organization,
                        application,
                    };
                    let org = organization.replace(' ', "-");
                    let app = application.replace(' ', "-");
                    let expected = [qualifier, &org, &app]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(".");
                    assert_eq!(apple_project(identity), expected);
                    let dirs = apple_dirs_at_home(&home, identity);
                    let data = home.join("Library/Application Support").join(&expected);
                    let cache = home.join("Library/Caches").join(&expected);
                    assert_eq!(dirs.data_dir.as_os_str(), data.as_os_str());
                    assert_eq!(dirs.config_dir.as_os_str(), data.as_os_str());
                    assert_eq!(dirs.cache_dir.as_os_str(), cache.as_os_str());
                }
            }
        }
    }

    #[test]
    fn path_construction_preserves_join_and_xdg_override_semantics() {
        let absolute = std::env::temp_dir().join("absolute XDG root");
        let home = std::env::temp_dir().join("home");
        for root in [
            PathBuf::from("relative"),
            home.clone(),
            absolute.clone(),
            PathBuf::from(""),
            PathBuf::from("/"),
            PathBuf::from("/tmp//"),
        ] {
            for project in ["", "a", "a/b", "../app", "/absolute", "c:\\app", "\0"] {
                let project = Path::new(project);
                let expected = root.join(".local/share").join(project);
                assert_eq!(
                    join_project(&root, ".local/share", project).as_os_str(),
                    expected.as_os_str()
                );
                for override_root in [
                    None,
                    Some(root.clone().into_os_string()),
                    Some(absolute.clone().into_os_string()),
                    Some("".into()),
                    Some("relative".into()),
                ] {
                    let expected = override_root
                        .as_ref()
                        .map(PathBuf::from)
                        .filter(|p| p.is_absolute())
                        .unwrap_or_else(|| home.join(".config"))
                        .join(project);
                    assert_eq!(
                        xdg_root_with(&home, override_root, ".config", project).as_os_str(),
                        expected.as_os_str()
                    );
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn non_unicode_home_and_xdg_roots_are_not_lossily_decoded() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        let home = PathBuf::from(OsString::from_vec(b"/home/a\xff".to_vec()));
        let xdg = OsString::from_vec(b"/xdg/b\xfe".to_vec());
        let project = Path::new("app");
        assert_eq!(
            join_project(&home, ".cache", project).as_os_str(),
            home.join(".cache").join(project).as_os_str()
        );
        assert_eq!(
            xdg_root_with(&home, Some(xdg.clone()), ".cache", project).as_os_str(),
            PathBuf::from(xdg).join(project).as_os_str()
        );
    }
}
