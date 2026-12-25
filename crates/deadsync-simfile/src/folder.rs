//! Answers what a song load asks about files from one listing of its folder.
//!
//! On Windows every question about a single file opens and closes that file,
//! which costs more than half as much as listing the whole folder.

use deadlib_os::listing::{Entry, EntryKind, Listing};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::ops::Range;
use std::path::{MAIN_SEPARATOR, Path, PathBuf, is_separator};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::cache::directory_entry_hash;

/// In a larger folder the names being looked up may be far apart. Past this
/// many entries each question goes to the file system instead.
const MAX_LISTED: usize = 64;

/// From this many files on, a listing costs less than asking for each.
const LISTING_PAYS_FROM: usize = if cfg!(windows) { 2 } else { 8 };

/// Names in the order they were listed. Loads after each other can share the
/// buffers.
#[derive(Default)]
pub(crate) struct FolderEntries {
    names: String,
    /// Where each name ends.
    entries: Vec<(usize, EntryKind)>,
}

impl FolderEntries {
    /// An entry whose name is not Unicode is only known to be there.
    fn push(&mut self, entry: &Entry<'_>) -> (&str, EntryKind) {
        let start = self.names.len();
        let kind = match entry.push_name(&mut self.names) {
            true => entry.kind(),
            false => EntryKind::Other,
        };
        self.entries.push((self.names.len(), kind));
        (&self.names[start..], kind)
    }

    fn iter(&self) -> impl Iterator<Item = (&str, EntryKind)> {
        let mut start = 0;
        self.entries.iter().map(move |&(end, kind)| {
            let name = &self.names[start..end];
            start = end;
            (name, kind)
        })
    }

    fn clear(&mut self) {
        self.names.clear();
        self.entries.clear();
    }

    /// Makes room for the entries of most song folders.
    fn reserve(&mut self) {
        self.names.reserve(512);
        self.entries.reserve(16);
    }
}

/// The folder of one simfile, listed as far as the questions so far needed.
pub(crate) struct SongFolder<'a> {
    simfile: &'a Path,
    dir: Option<&'a Path>,
    rest: Option<Listing>,
    seen: &'a mut FolderEntries,
    /// Whether an entry could not be read.
    failed: bool,
    /// Sum of the entries' hashes, or `None` once one of them failed.
    freshness: Option<u64>,
    wants_freshness: bool,
    canonical_simfile: Option<PathBuf>,
    /// The pack, once it is known to hold this folder itself and not a link.
    pack: Option<Arc<PackSlot>>,
}

impl<'a> SongFolder<'a> {
    /// `wants_freshness` tells that `freshness` will be asked for.
    pub(crate) fn new(
        simfile: &'a Path,
        wants_freshness: bool,
        seen: &'a mut FolderEntries,
    ) -> Self {
        seen.clear();
        Self {
            simfile,
            dir: simfile.parent(),
            rest: None,
            seen,
            failed: false,
            freshness: None,
            wants_freshness,
            canonical_simfile: None,
            pack: None,
        }
    }

    pub(crate) const fn simfile(&self) -> &'a Path {
        self.simfile
    }

    /// The simfile's path with every link resolved.
    pub(crate) fn canonical_simfile(&mut self, packs: Option<&PackFolders>) -> io::Result<&Path> {
        let path = match packs.and_then(|packs| packs.canonical_simfile(self)) {
            Some(path) => PathBuf::from(path),
            None => self.simfile.canonicalize()?,
        };
        Ok(self.canonical_simfile.insert(path))
    }

    /// The folder's path with every link resolved.
    pub(crate) fn canonical_dir(&mut self) -> io::Result<Cow<'_, Path>> {
        let name = self.simfile.file_name();
        if self.canonical_simfile.as_deref().and_then(Path::file_name) == name
            && let Some(name) = name.and_then(|name| name.to_str())
            && self.kind(name) == Some(EntryKind::File)
            && let Some(dir) = self.canonical_simfile.as_deref().and_then(Path::parent)
        {
            return Ok(Cow::Borrowed(dir));
        }
        let dir = self.dir.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "simfile path has no parent directory",
            )
        })?;
        dir.canonicalize().map(Cow::Owned)
    }

    /// Lists the folder if enough of these files are in it.
    pub(crate) fn expect<'p>(&mut self, files: impl Iterator<Item = &'p str>) {
        let own = files.filter(|path| self.own_name(path.trim()).is_some());
        if own.take(LISTING_PAYS_FROM).count() == LISTING_PAYS_FROM {
            self.open();
        }
    }

    fn open(&mut self) {
        if self.rest.is_none()
            && self.seen.entries.is_empty()
            && let Some(dir) = self.dir
            && let Ok(listing) = Listing::open(dir)
        {
            self.rest = Some(listing);
            self.freshness = Some(0);
            self.seen.reserve();
        }
    }

    fn next_entry(&mut self) -> Option<(&str, EntryKind)> {
        loop {
            match self.rest.as_mut()?.next_entry() {
                Some(Ok(entry)) => {
                    let (name, kind) = self.seen.push(&entry);
                    if self.wants_freshness {
                        let hash = directory_entry_hash(self.dir?, name, &entry).ok();
                        let sum = self.freshness.zip(hash);
                        self.freshness = sum.map(|(sum, hash)| sum.wrapping_add(hash));
                    }
                    return Some((name, kind));
                }
                Some(Err(_)) => {
                    self.failed = true;
                    self.freshness = None;
                }
                None => {
                    self.rest = None;
                    return None;
                }
            }
        }
    }

    fn list_all(&mut self) {
        self.open();
        while self.next_entry().is_some() {}
    }

    /// The names of all folders in it, if a complete listing shows no links.
    fn subfolders(&self) -> Option<Vec<OsString>> {
        let complete = self.rest.is_none()
            && !self.failed
            && !self.seen.entries.is_empty()
            && self.seen.iter().all(|(_, kind)| kind != EntryKind::Other);
        complete.then(|| {
            let folders = self
                .seen
                .iter()
                .filter(|&(_, kind)| kind == EntryKind::Folder);
            folders.map(|(name, _)| name.into()).collect()
        })
    }

    fn kind(&mut self, name: &str) -> Option<EntryKind> {
        if let Some((_, kind)) = self.seen.iter().find(|&(seen, _)| seen == name) {
            return Some(kind);
        }
        while self.seen.entries.len() < MAX_LISTED {
            let (seen, kind) = self.next_entry()?;
            if seen == name {
                return Some(kind);
            }
        }
        None
    }

    /// Whether `path` names a file, as `Path::is_file` tells it.
    pub(crate) fn has_file(&mut self, path: &str) -> bool {
        // A name that no listing holds in the same spelling is left to the
        // file system.
        let kind = match self.own_name(path) {
            Some(name) => self.kind(name),
            None => self.pack_kind(path),
        };
        match kind {
            Some(EntryKind::File) => true,
            Some(EntryKind::Folder) => false,
            Some(EntryKind::Other) | None => Path::new(path).is_file(),
        }
    }

    /// The part of a path below this folder.
    fn below<'p>(&self, path: &'p str) -> Option<&'p str> {
        path.strip_prefix(self.dir?.to_str()?)?
            .strip_prefix(is_separator)
    }

    /// The name of a path directly inside this folder.
    fn own_name<'p>(&self, path: &'p str) -> Option<&'p str> {
        self.below(path).and_then(literal_name)
    }

    /// Songs often share the pictures of their pack, as in `../banner.png`.
    fn pack_kind(&self, path: &str) -> Option<EntryKind> {
        let pack = self.pack.as_ref()?.get()?.as_ref()?;
        let name = self
            .below(path)?
            .strip_prefix("..")?
            .strip_prefix(is_separator)?;
        Some(pack.entry(literal_name(name)?)?.kind)
    }

    /// The entries' part of the folder's freshness hash.
    pub(crate) fn freshness(&mut self) -> Option<u64> {
        debug_assert!(self.wants_freshness);
        self.list_all();
        self.freshness
    }
}

/// `name` if it is a single name that is opened as written. Windows drops dots
/// and spaces from the end of a name.
fn literal_name(name: &str) -> Option<&str> {
    let literal = !name.contains(is_separator) && !(cfg!(windows) && name.ends_with(['.', ' ']));
    literal.then_some(name)
}

/// A pack folder's listing and its path with every link resolved.
struct PackFolder {
    canonical: String,
    names: String,
    /// Sorted by name.
    entries: Vec<PackEntry>,
}

struct PackEntry {
    name: Range<usize>,
    kind: EntryKind,
    /// Set for a song folder once it was listed.
    subfolders: OnceLock<Vec<OsString>>,
}

type PackSlot = OnceLock<Option<PackFolder>>;

impl PackFolder {
    fn read(dir: &Path) -> Option<Self> {
        let canonical = dir.canonicalize().ok()?;
        let canonical = canonical.into_os_string().into_string().ok()?;
        let mut names = String::new();
        let mut entries = Vec::new();
        let mut listing = Listing::open(dir).ok()?;
        while let Some(entry) = listing.next_entry() {
            let Ok(entry) = entry else { continue };
            let start = names.len();
            if entry.push_name(&mut names) {
                entries.push(PackEntry {
                    name: start..names.len(),
                    kind: entry.kind(),
                    subfolders: OnceLock::new(),
                });
            }
        }
        entries.sort_unstable_by(|left, right| {
            names[left.name.clone()].cmp(&names[right.name.clone()])
        });
        Some(Self {
            canonical,
            names,
            entries,
        })
    }

    fn entry(&self, name: &str) -> Option<&PackEntry> {
        let index = self
            .entries
            .binary_search_by(|entry| self.names[entry.name.clone()].cmp(name))
            .ok()?;
        Some(&self.entries[index])
    }
}

/// The pack folders of one library load, each resolved once for all workers.
///
/// Every worker of a load shares this. It holds one entry per pack that was
/// asked for and is dropped with the load's analyzer.
#[derive(Default)]
pub(crate) struct PackFolders(Mutex<HashMap<PathBuf, Arc<PackSlot>>>);

impl PackFolders {
    /// The simfile's path as `Path::canonicalize` returns it, if the listings
    /// show that no part of it below the pack is a link or spelled differently.
    fn canonical_simfile(&self, folder: &mut SongFolder<'_>) -> Option<String> {
        let dir = folder.dir?;
        let song = dir.file_name()?.to_str()?;
        let simfile = folder.simfile.file_name()?.to_str()?;
        let slot = self.pack(dir.parent()?);
        let pack = slot.get()?.as_ref()?;
        let entry = pack.entry(literal_name(song)?)?;
        if entry.kind != EntryKind::Folder {
            return None;
        }
        folder.pack = Some(Arc::clone(&slot));
        // The rest of the listing spares the library scan one of its own.
        folder.list_all();
        if let Some(names) = folder.subfolders() {
            let _ = entry.subfolders.set(names);
        }
        if folder.kind(literal_name(simfile)?)? != EntryKind::File {
            return None;
        }
        let length = pack.canonical.len() + song.len() + simfile.len() + 2;
        let mut path = String::with_capacity(length);
        path.push_str(&pack.canonical);
        for name in [song, simfile] {
            if !path.ends_with(MAIN_SEPARATOR) {
                path.push(MAIN_SEPARATOR);
            }
            path.push_str(name);
        }
        Some(path)
    }

    /// The names of the folders in a song's folder, if a song of this load
    /// showed them.
    pub(crate) fn subfolders(&self, song_dir: &Path) -> Option<Vec<OsString>> {
        let packs = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let pack = packs.get(song_dir.parent()?)?.get()?.as_ref()?;
        let entry = pack.entry(song_dir.file_name()?.to_str()?)?;
        entry.subfolders.get().cloned()
    }

    fn pack(&self, dir: &Path) -> Arc<PackSlot> {
        let pack = {
            let mut packs = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            match packs.get(dir) {
                Some(pack) => Arc::clone(pack),
                None => Arc::clone(packs.entry(dir.to_path_buf()).or_default()),
            }
        };
        pack.get_or_init(|| PackFolder::read(dir));
        pack
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "deadsync-simfile-folder-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
    }

    /// The path a load of whole packs finds, and whether its listings gave it.
    fn canonical(simfile: &Path) -> (Option<PathBuf>, bool) {
        let mut entries = FolderEntries::default();
        let packs = PackFolders::default();
        let mut folder = SongFolder::new(simfile, false, &mut entries);
        let listed = packs.canonical_simfile(&mut folder).is_some();
        let path = folder.canonical_simfile(Some(&packs)).ok();
        (path.map(Path::to_path_buf), listed)
    }

    #[test]
    fn listings_give_the_canonical_path_of_a_simfile() {
        let root = test_dir("canonical");
        let long = "l".repeat(120);
        for name in ["Plain", "Accént 日本", "Dots.. x", &long] {
            let song = root.join("Pack").join(name);
            write(&song.join("Song.sm"));
            for dir in [
                song.clone(),
                root.join("Pack/../Pack").join(name),
                root.join("./Pack/").join(name),
            ] {
                let simfile = dir.join("Song.sm");
                let expected = simfile.canonicalize().unwrap();
                assert_eq!(canonical(&simfile), (Some(expected), true));
            }
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_path_that_no_listing_shows_is_left_to_the_file_system() {
        let root = test_dir("canonical-fallback");
        let song = root.join("Pack/Song");
        write(&song.join("Song.sm"));
        write(&song.join("sub/x.sm"));
        for simfile in [
            song.join("song.SM"),
            root.join("Pack/SONG/Song.sm"),
            song.join("missing.sm"),
            root.join("Pack/Missing/Song.sm"),
            root.join("Missing/Song/Song.sm"),
            song.join("sub/../Song.sm"),
            PathBuf::from("Song.sm"),
        ] {
            assert_eq!(canonical(&simfile), (simfile.canonicalize().ok(), false));
        }
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_resolved() {
        use std::os::unix::fs::symlink;

        let root = test_dir("canonical-links");
        let song = root.join("Pack/Song");
        write(&song.join("Song.sm"));
        symlink(&song, root.join("Pack/Link")).unwrap();
        symlink(root.join("Pack"), root.join("PackLink")).unwrap();
        symlink(song.join("Song.sm"), song.join("Link.sm")).unwrap();
        symlink(root.join("none"), song.join("Broken.sm")).unwrap();
        for (simfile, listed) in [
            (root.join("Pack/Link/Song.sm"), false),
            (root.join("PackLink/Song/Song.sm"), true),
            (song.join("Link.sm"), false),
            (song.join("Broken.sm"), false),
        ] {
            assert_eq!(canonical(&simfile), (simfile.canonicalize().ok(), listed));
            let mut entries = FolderEntries::default();
            let mut folder = SongFolder::new(&simfile, false, &mut entries);
            assert_eq!(
                folder.has_file(simfile.to_str().unwrap()),
                simfile.is_file()
            );
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn listings_tell_files_like_the_file_system() {
        let root = test_dir("files");
        let mut entries = FolderEntries::default();
        for count in [0, 1, 5, 200] {
            let song = root.join(format!("Pack/Song{count}"));
            let simfile = song.join("Song.sm");
            write(&simfile);
            write(&song.join("gfx/bg.png"));
            write(&root.join("Pack/shared.png"));
            for index in 0..count {
                write(&song.join(format!("{index:03}.png")));
            }
            let base = song.to_str().unwrap();
            let paths = [
                "Song.sm",
                "song.SM",
                "000.png",
                "004.png",
                "199.png",
                "200.png",
                "gfx",
                "gfx/bg.png",
                "gfx/none.png",
                "../shared.png",
                "../SHARED.png",
                "../none.png",
                "../Song0",
                "../../Pack/shared.png",
                "..",
                ".",
                "",
                "000.png.",
                "000.png ",
                "Song.sm/",
                "./Song.sm",
            ]
            .map(|name| format!("{base}/{name}"));
            let packs = PackFolders::default();
            for packs in [None, Some(&packs)] {
                for listed in [false, true] {
                    let mut folder = SongFolder::new(&simfile, false, &mut entries);
                    if packs.is_some() {
                        folder.canonical_simfile(packs).unwrap();
                    }
                    if listed {
                        folder.expect(paths.iter().map(String::as_str));
                        assert!(folder.rest.is_some() || !folder.seen.entries.is_empty());
                    }
                    for path in &paths {
                        assert_eq!(folder.has_file(path), Path::new(path).is_file(), "{path}");
                    }
                }
            }
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_load_remembers_the_folders_of_a_song() {
        let root = test_dir("subfolders");
        for song in ["Flat", "Deep", "Unread"] {
            write(&root.join(song).join("Song.sm"));
        }
        write(&root.join("Deep/old/Song.sm"));
        write(&root.join("Deep/gfx/a.png"));
        let packs = PackFolders::default();
        let mut entries = FolderEntries::default();
        for song in ["Flat", "Deep"] {
            let simfile = root.join(song).join("Song.sm");
            let mut folder = SongFolder::new(&simfile, false, &mut entries);
            folder.canonical_simfile(Some(&packs)).unwrap();
        }

        assert_eq!(packs.subfolders(&root.join("Flat")), Some(Vec::new()));
        let mut deep = packs.subfolders(&root.join("Deep")).unwrap();
        deep.sort();
        assert_eq!(deep, ["gfx", "old"]);
        assert_eq!(packs.subfolders(&root.join("Unread")), None);
        assert_eq!(packs.subfolders(&root.join("Missing")), None);
        assert_eq!(packs.subfolders(&root), None);
        let _ = fs::remove_dir_all(root);
    }
}
