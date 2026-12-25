//! Folder listings that allocate nothing per entry where the system allows it.
//!
//! On Windows `std::fs::read_dir` allocates about five times per folder and
//! once more for every name. Listings through a handle need none of that and
//! take fewer calls into the system.

use std::ffi::OsString;
use std::fs::{self, DirEntry, Metadata, ReadDir};
use std::io;
use std::marker::PhantomData;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// What a folder's entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Folder,
    /// A link, or an entry whose type is unknown: only the file system knows
    /// what it leads to.
    Other,
}

/// When a file was last written and how long it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    /// Whole seconds since 1970, or 0 if it is older or the time is unknown.
    pub modified: u64,
    pub len: u64,
}

impl From<&Metadata> for FileStamp {
    fn from(metadata: &Metadata) -> Self {
        let modified = metadata.modified().ok();
        let modified = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        Self {
            modified: modified.map_or(0, |time| time.as_secs()),
            len: metadata.len(),
        }
    }
}

/// The entries of one folder, in the order of `std::fs::read_dir`.
pub struct Listing(Source);

#[cfg_attr(
    windows,
    expect(
        clippy::large_enum_variant,
        reason = "the buffer belongs on the stack, and nearly every listing uses it"
    )
)]
enum Source {
    Std(ReadDir),
    #[cfg(windows)]
    Native(native::Listing),
}

/// An entry of a [`Listing`].
pub struct Entry<'a> {
    kind: EntryKind,
    record: Record<'a>,
}

enum Record<'a> {
    /// Only a native record borrows from its listing.
    Std(DirEntry, PhantomData<&'a ()>),
    #[cfg(windows)]
    Native(native::Record<'a>),
}

impl Listing {
    /// Opens the folder.
    ///
    /// # Errors
    ///
    /// Returns the error of `std::fs::read_dir`.
    pub fn open(dir: &Path) -> io::Result<Self> {
        // Paths and file systems that the short way cannot handle take the
        // usual one, as do errors.
        #[cfg(windows)]
        if let Some(listing) = native::Listing::open(dir) {
            return Ok(Self(Source::Native(listing)));
        }
        fs::read_dir(dir).map(|entries| Self(Source::Std(entries)))
    }

    /// The next entry, or `None` at the end.
    pub fn next_entry(&mut self) -> Option<io::Result<Entry<'_>>> {
        match &mut self.0 {
            Source::Std(entries) => Some(entries.next()?.map(|entry| Entry {
                kind: std_kind(&entry),
                record: Record::Std(entry, PhantomData),
            })),
            #[cfg(windows)]
            Source::Native(listing) => Some(listing.next()?.map(|record| Entry {
                kind: record.kind(),
                record: Record::Native(record),
            })),
        }
    }
}

fn std_kind(entry: &DirEntry) -> EntryKind {
    match entry.file_type() {
        Ok(kind) if kind.is_file() => EntryKind::File,
        Ok(kind) if kind.is_dir() => EntryKind::Folder,
        _ => EntryKind::Other,
    }
}

impl Entry<'_> {
    #[must_use]
    pub const fn kind(&self) -> EntryKind {
        self.kind
    }

    /// Appends the entry's name, or nothing and returns false if the name is
    /// not valid Unicode.
    pub fn push_name(&self, text: &mut String) -> bool {
        match &self.record {
            Record::Std(entry, _) => match entry.file_name().to_str() {
                Some(name) => {
                    text.push_str(name);
                    true
                }
                None => false,
            },
            #[cfg(windows)]
            Record::Native(record) => record.push_name(text),
        }
    }

    #[must_use]
    pub fn file_name(&self) -> OsString {
        match &self.record {
            Record::Std(entry, _) => entry.file_name(),
            #[cfg(windows)]
            Record::Native(record) => record.file_name(),
        }
    }

    /// The stamp of the entry itself, not of what a link leads to.
    ///
    /// # Errors
    ///
    /// Returns the error of `std::fs::DirEntry::metadata`.
    pub fn stamp(&self) -> io::Result<FileStamp> {
        match &self.record {
            Record::Std(entry, _) => entry.metadata().map(|metadata| (&metadata).into()),
            #[cfg(windows)]
            Record::Native(record) => Ok(record.stamp()),
        }
    }
}

#[cfg(windows)]
mod native {
    use super::{EntryKind, FileStamp};
    use std::ffi::{OsString, c_void};
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::Path;

    #[cfg_attr(
        target_arch = "x86",
        link(
            name = "kernel32.dll",
            kind = "raw-dylib",
            modifiers = "+verbatim",
            import_name_type = "undecorated"
        )
    )]
    #[cfg_attr(
        not(target_arch = "x86"),
        link(name = "kernel32.dll", kind = "raw-dylib", modifiers = "+verbatim")
    )]
    unsafe extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *const c_void,
            disposition: u32,
            flags: u32,
            template: *mut c_void,
        ) -> *mut c_void;
        fn GetFileInformationByHandleEx(
            file: *mut c_void,
            class: i32,
            information: *mut c_void,
            size: u32,
        ) -> i32;
    }

    const FILE_LIST_DIRECTORY: u32 = 1;
    const FILE_SHARE_ALL: u32 = 7;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const INVALID_HANDLE_VALUE: isize = -1;
    const FILE_FULL_DIRECTORY_INFO: i32 = 14;
    const ERROR_NO_MORE_FILES: i32 = 18;

    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    /// Set in the tags of symbolic links and mount points.
    const NAME_SURROGATE: u32 = 0x2000_0000;

    /// Units that a path may have to go without the prefix for long paths.
    const MAX_PATH_UNITS: usize = 240;
    /// 1970 as a file time, which counts tenths of microseconds since 1601.
    const UNIX_EPOCH: u64 = 116_444_736_000_000_000;
    const TICKS_PER_SECOND: u64 = 10_000_000;

    // Offsets in a FILE_FULL_DIR_INFO, which has the same layout everywhere.
    const LAST_WRITE_TIME: usize = 24;
    const END_OF_FILE: usize = 40;
    const ATTRIBUTES: usize = 56;
    const NAME_BYTES: usize = 60;
    const REPARSE_TAG: usize = 64;
    const NAME: usize = 68;

    /// Holds the entries of most song folders.
    type Buffer = [u64; 512];

    pub(super) struct Listing {
        folder: OwnedHandle,
        /// Where the next record starts, or `None` if the buffer is used up.
        next: Option<usize>,
        failed: bool,
        buffer: Buffer,
    }

    /// One FILE_FULL_DIR_INFO, cut off after its name.
    pub(super) struct Record<'a>(&'a [u8]);

    impl Listing {
        /// `None` if `std::fs::read_dir` has to answer.
        pub(super) fn open(dir: &Path) -> Option<Self> {
            let path = folder_path(dir)?;
            // SAFETY: `path` ends with a NUL. The other pointers may be null.
            let folder = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_ALL,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS,
                    std::ptr::null_mut(),
                )
            };
            if folder as isize == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut listing = Self {
                // SAFETY: the call above returned this open handle.
                folder: unsafe { OwnedHandle::from_raw_handle(folder) },
                next: None,
                failed: false,
                buffer: [0; 512],
            };
            // Every folder but the root of a drive holds "." at least.
            listing.fill().ok()?.then_some(listing)
        }

        /// Reads the next records. False at the end of the folder.
        fn fill(&mut self) -> io::Result<bool> {
            // SAFETY: the buffer is writable, has the size given and is
            // aligned for the records' 64-bit fields.
            let filled = unsafe {
                GetFileInformationByHandleEx(
                    self.folder.as_raw_handle(),
                    FILE_FULL_DIRECTORY_INFO,
                    self.buffer.as_mut_ptr().cast(),
                    size_of::<Buffer>() as u32,
                )
            };
            if filled != 0 {
                self.next = Some(0);
                return Ok(true);
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(ERROR_NO_MORE_FILES) => Ok(false),
                _ => Err(error),
            }
        }

        pub(super) fn next(&mut self) -> Option<io::Result<Record<'_>>> {
            let start = loop {
                let Some(start) = self.next else {
                    if self.failed {
                        return None;
                    }
                    match self.fill() {
                        Ok(true) => continue,
                        Ok(false) => return None,
                        Err(error) => {
                            self.failed = true;
                            return Some(Err(error));
                        }
                    }
                };
                let record = self.record(start);
                let step = record.u32(0) as usize;
                let is_entry = !record.is_dots();
                self.next = (step != 0).then_some(start + step);
                if is_entry {
                    break start;
                }
            };
            Some(Ok(self.record(start)))
        }

        fn record(&self, start: usize) -> Record<'_> {
            // SAFETY: any initialized memory can be read as bytes.
            let bytes = unsafe {
                std::slice::from_raw_parts(self.buffer.as_ptr().cast::<u8>(), size_of::<Buffer>())
            };
            let record = Record(&bytes[start..]);
            let end = NAME + record.u32(NAME_BYTES) as usize;
            Record(&record.0[..end])
        }
    }

    impl Record<'_> {
        fn u32(&self, at: usize) -> u32 {
            let bytes = self.0[at..].first_chunk();
            u32::from_ne_bytes(*bytes.expect("the record holds the field"))
        }

        fn u64(&self, at: usize) -> u64 {
            let bytes = self.0[at..].first_chunk();
            u64::from_ne_bytes(*bytes.expect("the record holds the field"))
        }

        fn units(&self) -> impl Iterator<Item = u16> {
            let units = self.0[NAME..].chunks_exact(2);
            units.map(|unit| u16::from_ne_bytes([unit[0], unit[1]]))
        }

        /// Whether this is the folder itself or its parent.
        fn is_dots(&self) -> bool {
            self.0.len() <= NAME + 4 && self.units().all(|unit| unit == u16::from(b'.'))
        }

        pub(super) fn kind(&self) -> EntryKind {
            let attributes = self.u32(ATTRIBUTES);
            if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
                && self.u32(REPARSE_TAG) & NAME_SURROGATE != 0
            {
                EntryKind::Other
            } else if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                EntryKind::Folder
            } else {
                EntryKind::File
            }
        }

        pub(super) fn push_name(&self, text: &mut String) -> bool {
            let start = text.len();
            for unit in char::decode_utf16(self.units()) {
                let Ok(unit) = unit else {
                    text.truncate(start);
                    return false;
                };
                text.push(unit);
            }
            true
        }

        pub(super) fn file_name(&self) -> OsString {
            OsString::from_wide(&self.units().collect::<Vec<_>>())
        }

        pub(super) fn stamp(&self) -> FileStamp {
            let ticks = self.u64(LAST_WRITE_TIME).checked_sub(UNIX_EPOCH);
            FileStamp {
                modified: ticks.map_or(0, |ticks| ticks / TICKS_PER_SECOND),
                len: self.u64(END_OF_FILE),
            }
        }
    }

    /// The path of a folder ending with a separator and a NUL. The separator
    /// keeps Windows from dropping dots and spaces from the folder's name.
    fn folder_path(dir: &Path) -> Option<[u16; MAX_PATH_UNITS + 2]> {
        let is_separator = |unit: u16| unit == u16::from(b'\\') || unit == u16::from(b'/');
        let mut path = [0; MAX_PATH_UNITS + 2];
        let mut len = 0;
        for unit in dir.as_os_str().encode_wide() {
            if unit == 0 || len == MAX_PATH_UNITS {
                return None;
            }
            path[len] = unit;
            len += 1;
        }
        // A drive alone stands for its current folder.
        let last = *path[..len].last()?;
        if last == u16::from(b':') {
            return None;
        }
        if !is_separator(last) {
            path[len] = u16::from(b'\\');
        }
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn test_dir(name: &str) -> PathBuf {
        let name = format!("deadlib-os-listing-{name}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    type Seen = (OsString, Option<String>, EntryKind, FileStamp);

    fn listed(dir: &Path) -> Vec<Seen> {
        let mut listing = Listing::open(dir).unwrap();
        let mut entries = Vec::new();
        while let Some(entry) = listing.next_entry() {
            let entry = entry.unwrap();
            let mut name = String::from("before");
            let named = entry.push_name(&mut name);
            let name = name.strip_prefix("before").unwrap().to_string();
            assert!(named || name.is_empty());
            entries.push((
                entry.file_name(),
                named.then_some(name),
                entry.kind(),
                entry.stamp().unwrap(),
            ));
        }
        assert!(listing.next_entry().is_none());
        entries
    }

    fn read_dir(dir: &Path) -> Vec<Seen> {
        let entries = fs::read_dir(dir).unwrap().map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name();
            let text = name.to_str().map(str::to_string);
            let stamp = (&entry.metadata().unwrap()).into();
            (name, text, std_kind(&entry), stamp)
        });
        entries.collect()
    }

    #[test]
    fn listings_match_the_standard_library() {
        let root = test_dir("match");
        for count in [0, 1, 2, 3, 40, 500] {
            let dir = root.join(format!("Folder {count}"));
            fs::create_dir_all(&dir).unwrap();
            for index in 0..count {
                let name = match index % 5 {
                    0 => format!("{index}.sm"),
                    1 => format!("Accént 日本 🎵 {index}"),
                    2 => format!("{index}{}", "n".repeat(200)),
                    3 => format!(".{index}"),
                    _ => format!("..{index}"),
                };
                if index % 7 == 3 {
                    fs::create_dir(dir.join(name)).unwrap();
                } else {
                    fs::write(dir.join(name), vec![0; index * 3]).unwrap();
                }
            }
            let expected = read_dir(&dir);
            assert_eq!(expected.len(), count);
            for path in [
                dir.clone(),
                dir.join(""),
                dir.join("."),
                dir.join("..").join(dir.file_name().unwrap()),
                PathBuf::from(dir.to_str().unwrap().replace('\\', "/")),
            ] {
                assert_eq!(listed(&path), expected, "{path:?}");
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn errors_match_the_standard_library() {
        let root = test_dir("errors");
        fs::write(root.join("file"), b"").unwrap();
        for path in [root.join("missing"), root.join("file"), PathBuf::new()] {
            let expected = fs::read_dir(&path).map(|_| ()).unwrap_err();
            let error = Listing::open(&path).map(|_| ()).unwrap_err();
            assert_eq!(error.raw_os_error(), expected.raw_os_error(), "{path:?}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn old_files_keep_their_stamp() {
        let root = test_dir("times");
        let file = fs::File::create(root.join("file")).unwrap();
        let epoch = UNIX_EPOCH;
        for (time, modified) in [
            (
                epoch + std::time::Duration::from_millis(1_234_567_890_999),
                1_234_567_890,
            ),
            (epoch + std::time::Duration::from_millis(999), 0),
            (epoch, 0),
            (epoch - std::time::Duration::from_secs(86_400), 0),
        ] {
            file.set_modified(time).unwrap();
            assert_eq!(listed(&root)[0].3, FileStamp { modified, len: 0 });
            assert_eq!(listed(&root), read_dir(&root));
        }
        drop(file);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_are_other_entries() {
        let root = test_dir("links");
        fs::create_dir(root.join("folder")).unwrap();
        for target in ["folder", "missing"] {
            std::os::unix::fs::symlink(root.join(target), root.join(format!("to {target}")))
                .unwrap();
        }
        let entries = listed(&root);
        assert_eq!(entries, read_dir(&root));
        let links = entries.iter().filter(|entry| entry.2 == EntryKind::Other);
        assert_eq!(links.count(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn unusual_windows_names_match_the_standard_library() {
        use std::os::windows::ffi::OsStringExt;

        let root = test_dir("names").canonicalize().unwrap();
        let plain = PathBuf::from(root.to_str().unwrap().strip_prefix(r"\\?\").unwrap());
        for name in ["space ", "dots..", "dot.", &"long".repeat(60)] {
            let dir = root.join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(name), name).unwrap();
            fs::write(dir.join(OsString::from_wide(&[0x61, 0xd800, 0x62])), b"").unwrap();
            for path in [dir, plain.join(name)] {
                match fs::read_dir(&path) {
                    Ok(_) => assert_eq!(listed(&path), read_dir(&path), "{path:?}"),
                    Err(error) => assert_eq!(
                        Listing::open(&path).map(|_| ()).unwrap_err().raw_os_error(),
                        error.raw_os_error()
                    ),
                }
            }
        }
        assert_eq!(listed(&root.join("dots..")).len(), 2);
        assert_eq!(
            listed(&plain.join("space ")),
            read_dir(&plain.join("space "))
        );
        fs::remove_dir_all(root).unwrap();
    }
}
