//! Build-time asset staging. Deliberately overwrites every source file and
//! keeps destination-only entries, just like the previous copy operation.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

struct FileCopy {
    source: PathBuf,
    destination: PathBuf,
    regular: bool,
}

#[derive(Default)]
struct CopyPlan {
    directories: Vec<PathBuf>,
    files: Vec<FileCopy>,
}

/// Stage a named source directory under an existing Cargo profile directory.
pub fn copy_assets(source: &Path, target: &Path) -> io::Result<()> {
    // Preserve the build script's original behavior when assets are absent
    // or the initial metadata lookup fails.
    let Ok(metadata) = fs::metadata(source) else {
        return Ok(());
    };
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("Path \"{}\" is not a directory!", source.display()),
        ));
    }
    let name = source
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid folder from"))?;
    if source.to_str().is_none() {
        return Err(invalid_path());
    }

    // Retain the preflight scan, parent-first directory creation, and
    // depth-first file order. A malformed source tree must fail before
    // changing the destination. Do not collect unused directory byte sizes.
    let mut plan = CopyPlan::default();
    scan(source, target.join(name), &mut plan)?;
    for directory in plan.directories {
        if !directory.exists() {
            fs::create_dir(directory)?;
        }
    }
    for file in plan.files {
        if !file.regular {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Path \"{}\" is not a file!", file.source.display()),
            ));
        }
        // std::fs::copy already uses each platform's native copy facility
        // and overwrites/copies permissions. No redundant exists/is_file
        // queries or destination path reconstruction are needed.
        fs::copy(file.source, file.destination)?;
    }
    Ok(())
}

fn invalid_path() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "Invalid path")
}

fn scan(source: &Path, destination: PathBuf, plan: &mut CopyPlan) -> io::Result<()> {
    plan.directories.push(destination.clone());
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        // The previous scanner required a UTF-8 source path. Since the
        // parent has already been validated, only check the new component.
        if name.to_str().is_none() {
            return Err(invalid_path());
        }
        let source = entry.path();
        let destination = destination.join(name);
        // DirEntry metadata is supplied by directory enumeration on Windows.
        // Follow links explicitly to preserve the old scanner's treatment
        // of linked files, linked directories and dangling links.
        let kind = entry.metadata()?.file_type();
        let kind = if kind.is_symlink() {
            fs::metadata(&source)?.file_type()
        } else {
            kind
        };
        if kind.is_dir() {
            scan(&source, destination, plan)?;
        } else {
            plan.files.push(FileCopy {
                source,
                destination,
                regular: kind.is_file(),
            });
        }
    }
    Ok(())
}
