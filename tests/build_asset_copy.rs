#[path = "../build_support/copy_assets.rs"]
mod asset_copy;
#[path = "support/temp_dir.rs"]
mod temp_dir;

use asset_copy::copy_assets;
use std::{fs, io, path::Path};
use temp_dir::Directory;

#[test]
fn copy_preserves_nested_layout_empty_directories_and_overwrites() {
    let root = Directory::new("build-assets");
    let source = root.0.join("assets");
    let target = root.0.join("profile");
    fs::create_dir_all(source.join("nested/empty")).unwrap();
    fs::create_dir(&target).unwrap();
    let name = "nested/\u{661f}\u{66f2}.txt";
    fs::write(source.join(name), b"first contents").unwrap();
    fs::write(source.join("zero.bin"), []).unwrap();

    copy_assets(&source, &target).unwrap();
    let output = target.join("assets");
    assert_eq!(fs::read(output.join(name)).unwrap(), b"first contents");
    assert_eq!(fs::read(output.join("zero.bin")).unwrap(), b"");
    assert!(output.join("nested/empty").is_dir());

    fs::write(output.join("stale.txt"), b"keep").unwrap();
    fs::write(source.join(name), b"x").unwrap();
    fs::write(source.join("added.txt"), b"new").unwrap();
    copy_assets(&source, &target).unwrap();
    assert_eq!(fs::read(output.join(name)).unwrap(), b"x");
    assert_eq!(fs::read(output.join("added.txt")).unwrap(), b"new");
    assert_eq!(fs::read(output.join("stale.txt")).unwrap(), b"keep");
    assert!(output.join("nested/empty").is_dir());
}

#[test]
fn missing_source_is_a_noop_and_invalid_root_fails() {
    let root = Directory::new("build-assets-missing");
    let source = root.0.join("assets");
    let target = root.0.join("missing-profile");
    copy_assets(&source, &target).unwrap();
    assert!(!target.exists());

    fs::write(&source, b"not a directory").unwrap();
    assert_eq!(
        copy_assets(&source, &target).unwrap_err().kind(),
        io::ErrorKind::NotADirectory
    );
    assert!(!target.exists());
    fs::remove_file(&source).unwrap();
    fs::create_dir(&source).unwrap();
    assert!(copy_assets(&source, &target).is_err());
    // Like the original, this operation does not create the Cargo profile
    // parent directory.
    assert!(!target.exists());
}

#[test]
fn existing_destination_entries_and_copy_errors_keep_previous_semantics() {
    let root = Directory::new("build-assets-collision");
    let source = root.0.join("assets");
    let target = root.0.join("profile");
    fs::create_dir_all(source.join("empty")).unwrap();
    fs::create_dir_all(target.join("assets")).unwrap();
    let output = target.join("assets");
    fs::write(output.join("empty"), b"unchanged").unwrap();

    // The former directory phase skipped an existing destination entry,
    // even if it was a file. An empty source directory has nothing to copy.
    copy_assets(&source, &target).unwrap();
    assert_eq!(fs::read(output.join("empty")).unwrap(), b"unchanged");

    fs::create_dir(source.join("another-directory")).unwrap();
    fs::write(source.join("file"), b"contents").unwrap();
    fs::create_dir(output.join("file")).unwrap();
    assert!(copy_assets(&source, &target).is_err());
    // All source directories are created before the first file is copied.
    assert!(output.join("another-directory").is_dir());
    assert!(output.join("file").is_dir());
}

#[cfg(unix)]
#[test]
fn invalid_source_component_is_rejected_during_preflight() {
    use std::os::unix::ffi::OsStringExt;
    let root = Directory::new("build-assets-utf8");
    let source = root.0.join("assets");
    let target = root.0.join("profile");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(source.join("valid"), b"valid").unwrap();
    let invalid = std::ffi::OsString::from_vec(vec![b'f', 0xff]);
    fs::write(source.join(invalid), b"invalid").unwrap();
    assert_eq!(
        copy_assets(&source, &target).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert!(!target.join("assets").exists());
}

#[cfg(unix)]
fn link_file(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

#[cfg(unix)]
fn link_directory(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

#[cfg(windows)]
fn link_file(from: &Path, to: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(from, to)
}

#[cfg(windows)]
fn link_directory(from: &Path, to: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_dir(from, to)
}

#[cfg(any(unix, windows))]
#[test]
fn follows_source_links_and_detects_dangling_links_before_copying() {
    let root = Directory::new("build-assets-links");
    let source = root.0.join("assets");
    let target = root.0.join("profile");
    let linked = root.0.join("linked");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();
    fs::create_dir(&linked).unwrap();
    fs::write(linked.join("original"), b"linked-file").unwrap();
    if let Err(error) = link_file(&linked.join("original"), &source.join("file-link")) {
        #[cfg(windows)]
        if error.raw_os_error() == Some(1314) {
            eprintln!("Skipping source symlink check: Windows symlink privilege unavailable");
            return;
        }
        panic!("creating test symlink: {error}");
    }
    link_directory(&linked, &source.join("dir-link")).unwrap();
    copy_assets(&source, &target).unwrap();
    let output = target.join("assets");
    assert_eq!(fs::read(output.join("file-link")).unwrap(), b"linked-file");
    assert_eq!(
        fs::read(output.join("dir-link/original")).unwrap(),
        b"linked-file"
    );
    assert!(
        !fs::symlink_metadata(output.join("file-link"))
            .unwrap()
            .is_symlink()
    );
    assert!(
        !fs::symlink_metadata(output.join("dir-link"))
            .unwrap()
            .is_symlink()
    );

    let new_target = root.0.join("other-profile");
    fs::create_dir(&new_target).unwrap();
    link_file(&linked.join("missing"), &source.join("dangling")).unwrap();
    assert!(copy_assets(&source, &new_target).is_err());
    assert!(!new_target.join("assets").exists());
}

#[cfg(unix)]
#[test]
fn copied_file_permissions_match_source() {
    use std::os::unix::fs::PermissionsExt;
    let root = Directory::new("build-assets-mode");
    let source = root.0.join("assets");
    let target = root.0.join("profile");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(source.join("asset"), b"bytes").unwrap();
    fs::set_permissions(source.join("asset"), fs::Permissions::from_mode(0o640)).unwrap();
    copy_assets(&source, &target).unwrap();
    assert_eq!(
        fs::metadata(target.join("assets/asset"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o640
    );
}

#[cfg(windows)]
#[test]
fn copied_file_permissions_match_source() {
    let root = Directory::new("build-assets-mode");
    let source = root.0.join("assets");
    let target = root.0.join("profile");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();
    let file = source.join("asset");
    fs::write(&file, b"bytes").unwrap();
    let mut permissions = fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions).unwrap();
    copy_assets(&source, &target).unwrap();
    let output = target.join("assets/asset");
    assert!(fs::metadata(&output).unwrap().permissions().readonly());
    // Restore writable test files so the owned temporary directory can be
    // removed on Windows.
    for file in [&file, &output] {
        let mut permissions = fs::metadata(file).unwrap().permissions();
        permissions.set_readonly(false);
        fs::set_permissions(file, permissions).unwrap();
    }
}
