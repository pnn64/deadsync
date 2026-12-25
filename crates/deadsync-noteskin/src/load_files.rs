//! What one skin load has already read from disk.
//!
//! A skin's buttons, colors and elements keep naming the same folders and
//! models. While a [`Scope`] is alive, this thread lists each folder and parses
//! each model once. The scope ends with the load, so a later load sees every
//! change on disk.

use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use deadlib_hash::FxHashMap;

use crate::model::{ItgModelAutoRot, ItgResolvedModelLayer, ItgResolvedModelTexture};

#[derive(Default)]
struct Files {
    folders: FxHashMap<PathBuf, Rc<Folder>>,
    /// Keyed by the meshes and the materials file. Texture paths keep the
    /// spelling of these two, which `Path` equality would ignore.
    models: FxHashMap<[OsString; 2], Option<Rc<[ItgResolvedModelLayer]>>>,
    bones: FxHashMap<PathBuf, Option<ItgModelAutoRot>>,
    /// The last bones file. The model's meshes usually come next, from the
    /// same file.
    model_text: Option<(PathBuf, String)>,
    /// Keyed by the spelling of the animated texture's INI file.
    textures: FxHashMap<OsString, Option<ItgResolvedModelTexture>>,
    texts: FxHashMap<PathBuf, Rc<String>>,
}

thread_local! {
    static FILES: RefCell<Option<Files>> = const { RefCell::new(None) };
}

/// Keeps what this thread reads until it is dropped.
pub(crate) struct Scope {
    outer: Option<Files>,
}

impl Scope {
    /// Start with nothing read. Paths and models depend on the skin's search
    /// folders and overrides, so a nested load never shares its outer load's.
    pub(crate) fn new() -> Self {
        Self {
            outer: FILES.replace(Some(Files::default())),
        }
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        FILES.set(self.outer.take());
    }
}

/// The names in one folder, in the order the file system lists them.
#[derive(Default)]
pub(crate) struct Folder {
    names: String,
    entries: Vec<FolderEntry>,
}

struct FolderEntry {
    end: usize,
    kind: EntryKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    File,
    Dir,
    /// A link, or an entry whose type the listing does not tell.
    Unknown,
}

/// A name in a [`Folder`].
#[derive(Clone, Copy)]
pub(crate) struct Listed<'a> {
    pub name: &'a str,
    kind: EntryKind,
}

impl Listed<'_> {
    /// Directory enumeration already knows ordinary entry types. Follow links
    /// (and retain the metadata fallback on errors).
    pub(crate) fn is_file(self, dir: &Path) -> bool {
        match self.kind {
            EntryKind::Unknown => dir.join(self.name).is_file(),
            kind => kind == EntryKind::File,
        }
    }

    pub(crate) fn is_dir(self, dir: &Path) -> bool {
        match self.kind {
            EntryKind::Unknown => dir.join(self.name).is_dir(),
            kind => kind == EntryKind::Dir,
        }
    }
}

impl Folder {
    fn read(dir: &Path) -> io::Result<Self> {
        let mut folder = Self::default();
        for entry in fs::read_dir(dir)?.flatten() {
            let name = entry.file_name();
            // Skin files are looked up by text, which cannot name the others.
            let Some(name) = name.to_str() else {
                continue;
            };
            folder.names.push_str(name);
            folder.entries.push(FolderEntry {
                end: folder.names.len(),
                kind: match entry.file_type() {
                    Ok(kind) if kind.is_symlink() => EntryKind::Unknown,
                    Ok(kind) if kind.is_dir() => EntryKind::Dir,
                    Ok(kind) if kind.is_file() => EntryKind::File,
                    _ => EntryKind::Unknown,
                },
            });
        }
        Ok(folder)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Listed<'_>> {
        let mut start = 0;
        self.entries.iter().map(move |entry| {
            let name = &self.names[start..entry.end];
            start = entry.end;
            Listed {
                name,
                kind: entry.kind,
            }
        })
    }

    /// The first entry with this name, ignoring ASCII case.
    pub(crate) fn find(&self, name: &str) -> Option<Listed<'_>> {
        self.iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
    }
}

/// List `dir`, or reuse this load's listing. Failures are not kept.
pub(crate) fn folder(dir: &Path) -> io::Result<Rc<Folder>> {
    let kept = FILES.with_borrow(|files| files.as_ref()?.folders.get(dir).cloned());
    if let Some(folder) = kept {
        return Ok(folder);
    }
    let folder = Rc::new(Folder::read(dir)?);
    FILES.with_borrow_mut(|files| {
        if let Some(files) = files {
            files.folders.insert(dir.to_path_buf(), Rc::clone(&folder));
        }
    });
    Ok(folder)
}

/// Whether a folder this load has listed holds a file with exactly this name.
/// Says nothing about folders that are not listed yet.
pub(crate) fn is_listed_file(path: &Path) -> bool {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(OsStr::to_str))
    else {
        return false;
    };
    FILES.with_borrow(|files| {
        files
            .as_ref()
            .and_then(|files| files.folders.get(parent))
            .is_some_and(|folder| {
                folder
                    .iter()
                    .any(|entry| entry.kind == EntryKind::File && entry.name == name)
            })
    })
}

/// The text of a small file, read at most once in this load. Failures are not
/// kept.
pub(crate) fn text(path: &Path) -> io::Result<Rc<String>> {
    let kept = FILES.with_borrow(|files| files.as_ref()?.texts.get(path).cloned());
    if let Some(text) = kept {
        return Ok(text);
    }
    let text = Rc::new(fs::read_to_string(path)?);
    FILES.with_borrow_mut(|files| {
        if let Some(files) = files {
            files.texts.insert(path.to_path_buf(), Rc::clone(&text));
        }
    });
    Ok(text)
}

/// The texture an animated texture file describes, resolved at most once in
/// this load.
pub(crate) fn animated_texture(
    ini: &Path,
    resolve: impl FnOnce() -> Option<ItgResolvedModelTexture>,
) -> Option<ItgResolvedModelTexture> {
    let kept = FILES.with_borrow(|files| files.as_ref()?.textures.get(ini.as_os_str()).cloned());
    if let Some(texture) = kept {
        return texture;
    }
    // Resolving lists folders, so nothing may be borrowed here.
    let texture = resolve();
    FILES.with_borrow_mut(|files| {
        if let Some(files) = files {
            files
                .textures
                .insert(ini.as_os_str().to_owned(), texture.clone());
        }
    });
    texture
}

/// The layers of a model, parsed at most once in this load.
pub(crate) fn model_layers(
    meshes: &Path,
    materials: &Path,
    parse: impl FnOnce() -> Option<Vec<ItgResolvedModelLayer>>,
) -> Option<Vec<ItgResolvedModelLayer>> {
    if FILES.with_borrow(Option::is_none) {
        return parse();
    }
    let key = [meshes, materials].map(|path| path.as_os_str().to_owned());
    let kept = FILES.with_borrow(|files| files.as_ref()?.models.get(&key).cloned());
    if let Some(kept) = kept {
        return kept.map(|layers| layers.to_vec());
    }
    // Parsing lists folders, so nothing may be borrowed here.
    let layers = parse();
    FILES.with_borrow_mut(|files| {
        if let Some(files) = files {
            files.models.insert(key, layers.as_deref().map(Rc::from));
        }
    });
    layers
}

/// The rotation keys in a bones file, parsed at most once in this load.
pub(crate) fn model_auto_rot(
    bones: &Path,
    parse: impl FnOnce(&str) -> Option<ItgModelAutoRot>,
) -> Option<ItgModelAutoRot> {
    FILES.with_borrow_mut(|files| {
        let Some(files) = files else {
            return parse(&fs::read_to_string(bones).ok()?);
        };
        if let Some(kept) = files.bones.get(bones) {
            return kept.clone();
        }
        let text = fs::read_to_string(bones).ok();
        let auto_rot = text.as_deref().and_then(parse);
        files.bones.insert(bones.to_path_buf(), auto_rot.clone());
        files.model_text = text.map(|text| (bones.to_path_buf(), text));
        auto_rot
    })
}

/// The text of a model's meshes, taken from its bones when this load has just
/// read them from the same file.
pub(crate) fn model_text(meshes: &Path) -> io::Result<String> {
    let kept = FILES.with_borrow_mut(|files| {
        files
            .as_mut()?
            .model_text
            .take_if(|(path, _)| path.as_path() == meshes)
    });
    match kept {
        Some((_, text)) => Ok(text),
        None => fs::read_to_string(meshes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let folder = folder(dir).unwrap();
        let mut names: Vec<_> = folder.iter().map(|entry| entry.name.to_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_scope_keeps_what_it_read_until_it_ends() {
        let dir = std::env::temp_dir().join(format!("deadsync-load-files-{}", std::process::id()));
        fs::create_dir_all(dir.join("Sub")).unwrap();
        let model = dir.join("Model.txt");
        fs::write(&model, "one").unwrap();
        {
            let _scope = Scope::new();
            assert!(!is_listed_file(&model), "nothing is listed yet");
            assert_eq!(names(&dir), ["Model.txt", "Sub"]);
            assert!(is_listed_file(&model));
            assert!(!is_listed_file(&dir.join("Sub")));
            assert!(!is_listed_file(&dir.join("model.txt")));
            assert_eq!(**text(&model).unwrap(), *"one");

            fs::write(&model, "two").unwrap();
            fs::write(dir.join("New.txt"), "").unwrap();
            assert_eq!(names(&dir), ["Model.txt", "Sub"]);
            assert_eq!(**text(&model).unwrap(), *"one");
            {
                let _nested = Scope::new();
                assert_eq!(names(&dir), ["Model.txt", "New.txt", "Sub"]);
                assert_eq!(**text(&model).unwrap(), *"two");
            }
            assert_eq!(names(&dir), ["Model.txt", "Sub"]);
        }
        assert_eq!(names(&dir), ["Model.txt", "New.txt", "Sub"]);
        assert_eq!(**text(&model).unwrap(), *"two");
        assert!(!is_listed_file(&model), "nothing is kept without a scope");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn meshes_take_the_text_of_their_bones() {
        let dir = std::env::temp_dir().join(format!("deadsync-load-model-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let [model, other] = ["model.txt", "other.txt"].map(|name| dir.join(name));
        fs::write(&model, "bones").unwrap();
        fs::write(&other, "other").unwrap();
        let mut parsed = 0;
        let mut parse = |text: &str| {
            assert_eq!(text, "bones");
            parsed += 1;
            None
        };
        {
            let _scope = Scope::new();
            assert!(model_auto_rot(&model, &mut parse).is_none());
            assert!(model_auto_rot(&model, &mut parse).is_none());
            fs::write(&model, "changed").unwrap();
            assert_eq!(model_text(&other).unwrap(), "other");
            assert_eq!(model_text(&model).unwrap(), "bones");
            assert_eq!(model_text(&model).unwrap(), "changed", "only taken once");
        }
        assert!(model_auto_rot(&dir.join("missing.txt"), &mut parse).is_none());
        assert_eq!(parsed, 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
