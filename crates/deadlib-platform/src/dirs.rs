//! Native per-application roots and host-friendly path display.

use std::path::Path;
#[cfg(all(windows, test))]
use std::path::PathBuf;

pub use deadlib_os::dirs::{AppIdentity, NativeDirs, native_dirs};

#[cfg(all(windows, test))]
fn known_folder(
    id: &windows_sys::core::GUID,
    allocator: &crate::windows_shell_path::ComTaskAllocator,
) -> Option<PathBuf> {
    use crate::windows_shell_path::ShellPath;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::S_OK;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;

    let mut path = null_mut();
    // SAFETY: the ID and out pointer are valid. A null token selects the
    // current user and zero flags request the current known-folder location.
    let result = unsafe { SHGetKnownFolderPath(id, 0, null_mut(), &mut path) };
    if result != S_OK {
        // SAFETY: the API requires freeing its out pointer even on failure.
        unsafe { allocator.free(path) };
        return None;
    }
    // SAFETY: success transfers a NUL-terminated COM-allocated path.
    unsafe { ShellPath::from_raw(path, allocator) }.into_path_buf()
}

/// Returns a host-friendly shorthand for an absolute path when a stable home
/// or application-data environment prefix is available.
#[must_use]
pub fn path_shorthand(path: &Path) -> String {
    if let Some(short) = try_path_shorthand(path) {
        return short;
    }
    path.display().to_string()
}

#[cfg(target_os = "windows")]
fn try_path_shorthand(path: &Path) -> Option<String> {
    for (var, label) in [
        ("APPDATA", "%APPDATA%"),
        ("LOCALAPPDATA", "%LOCALAPPDATA%"),
        ("USERPROFILE", "%USERPROFILE%"),
    ] {
        if let Some(replaced) = replace_path_prefix(path, &std::env::var_os(var)?, label) {
            return Some(replaced);
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn try_path_shorthand(path: &Path) -> Option<String> {
    replace_path_prefix(path, &std::env::var_os("HOME")?, "~")
}

fn replace_path_prefix(path: &Path, prefix: &std::ffi::OsStr, label: &str) -> Option<String> {
    let rest = path.strip_prefix(Path::new(prefix)).ok()?;
    if rest.as_os_str().is_empty() {
        return Some(label.to_owned());
    }
    Some(format!(
        "{label}{}{}",
        std::path::MAIN_SEPARATOR,
        rest.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_native_roots_preserve_app_data_layout() {
        use crate::windows_shell_path::ComTaskAllocator;
        use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_RoamingAppData};

        let allocator = ComTaskAllocator::new().expect("the COM task allocator is available");
        let local =
            known_folder(&FOLDERID_LocalAppData, &allocator).expect("Local AppData is available");
        let roaming = known_folder(&FOLDERID_RoamingAppData, &allocator)
            .expect("Roaming AppData is available");
        for organization in ["", "Example Org"] {
            let roots = native_dirs(AppIdentity {
                qualifier: "org",
                organization,
                application: "App With Spaces",
            })
            .expect("native roots are available");
            let roaming = roaming.join(organization).join("App With Spaces");
            assert_eq!(roots.data_dir, roaming.join("data"));
            assert_eq!(roots.config_dir, roaming.join("config"));
            assert_eq!(
                roots.cache_dir,
                local
                    .join(organization)
                    .join("App With Spaces")
                    .join("cache")
            );
        }
    }

    #[test]
    fn native_roots_follow_the_supplied_identity() {
        let roots = |application| {
            native_dirs(AppIdentity {
                qualifier: "org",
                organization: "Example",
                application,
            })
            .expect("native roots are available on the test host")
        };
        let first = roots("FirstApp");
        let second = roots("SecondApp");
        assert_ne!(first.data_dir, second.data_dir);
        assert_ne!(first.cache_dir, second.cache_dir);
        assert_ne!(first.config_dir, second.config_dir);
        assert!(first.data_dir.is_absolute());
        assert!(first.cache_dir.is_absolute());
    }

    #[test]
    fn path_prefix_replacement_keeps_the_same_relative_target() {
        let path = Path::new("/home/user/.example-app/save");
        let result = replace_path_prefix(path, std::ffi::OsStr::new("/home/user"), "~");
        assert_eq!(
            result,
            Some(format!("~{}.example-app/save", std::path::MAIN_SEPARATOR))
        );
    }

    #[test]
    fn path_prefix_replacement_uses_label_for_exact_match() {
        assert_eq!(
            replace_path_prefix(
                Path::new("/home/user"),
                std::ffi::OsStr::new("/home/user"),
                "~"
            )
            .as_deref(),
            Some("~")
        );
    }

    #[test]
    fn path_prefix_replacement_rejects_an_unrelated_root() {
        assert_eq!(
            replace_path_prefix(
                Path::new("/var/log/example-app.log"),
                std::ffi::OsStr::new("/home/user"),
                "~"
            ),
            None
        );
    }

    #[test]
    fn path_shorthand_falls_back_to_the_full_path() {
        let path = Path::new("/definitely/not/a/home/dir/x");
        assert_eq!(path_shorthand(path), path.display().to_string());
    }
}
