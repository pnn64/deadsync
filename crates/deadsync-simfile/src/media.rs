use deadsync_chart::SongData;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const BG_ANIMATIONS_DIR: &str = "BGAnimations";
pub const RANDOM_MOVIES_DIR: &str = "RandomMovies";
pub const SONG_MOVIES_DIR: &str = "SongMovies";

const BACKGROUND_MAPPING_FILE: &str = "BackgroundMapping.ini";
const BGCHANGE_MOVIE_EXTENSIONS: [&str; 12] = [
    "avi", "f4v", "flv", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "ogv", "webm", "wmv",
];
const SONG_ART_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "bmp"];

#[inline]
fn extension_matches(ext: &str, extensions: &[&str]) -> bool {
    extensions
        .iter()
        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

// Enumeration supplies ordinary file types. Follow link targets (and retain
// Path::is_file's error handling) only when that cached type is insufficient.
pub(crate) fn song_asset_entry_is_file(entry: &fs::DirEntry, path: &Path) -> bool {
    match entry.file_type() {
        Ok(kind) if !kind.is_symlink() => kind.is_file(),
        _ => path.is_file(),
    }
}

#[must_use]
pub fn collapse_song_asset_path(path: &str) -> String {
    collapse_song_asset_path_with(path, false)
}

pub(crate) fn collapse_song_asset_path_like_itg(path: &str) -> Cow<'_, str> {
    // Most asset tags already name a normalized file. Keep their bytes borrowed;
    // only the compatibility normalizer needs an owned scratch string.
    let normalized = path.is_empty()
        || path == "/"
        || (!path.as_bytes().contains(&b'\\')
            && path
                .strip_prefix('/')
                .unwrap_or(path)
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != ".."));
    if normalized {
        Cow::Borrowed(path)
    } else {
        Cow::Owned(collapse_song_asset_path_with(path, true))
    }
}

fn collapse_song_asset_path_with(path: &str, backslash_separator: bool) -> String {
    let has_root = path.starts_with('/') || (backslash_separator && path.starts_with('\\'));
    let content_start = usize::from(has_root);
    let mut collapsed = String::with_capacity(path.len());
    if has_root {
        collapsed.push('/');
    }
    for part in path.split(|ch| ch == '/' || (backslash_separator && ch == '\\')) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            let last_start = collapsed
                .rfind('/')
                .map_or(content_start, |separator| separator + 1);
            if last_start < collapsed.len() && &collapsed[last_start..] != ".." {
                let new_len = if last_start > content_start {
                    last_start - 1
                } else {
                    content_start
                };
                collapsed.truncate(new_len);
            } else {
                if collapsed.len() > content_start {
                    collapsed.push('/');
                }
                collapsed.push_str("..");
            }
            continue;
        }
        if collapsed.len() > content_start {
            collapsed.push('/');
        }
        collapsed.push_str(part);
    }
    collapsed
}

#[must_use]
pub fn resolve_song_dir_entry_ci(base: &Path, name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(base).ok()?;
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(name)
        {
            return Some(entry.path());
        }
    }
    None
}

#[must_use]
pub fn resolve_song_path_like_itg(song_dir: &Path, asset_tag: &str) -> Option<PathBuf> {
    let asset_tag = asset_tag.trim();
    if asset_tag.is_empty() {
        return None;
    }

    let collapsed = collapse_song_asset_path_like_itg(asset_tag);
    if collapsed.is_empty() {
        let is_current_dir = asset_tag
            .split(['/', '\\'])
            .all(|part| part.is_empty() || part == ".");
        return (is_current_dir && song_dir.is_dir()).then(|| song_dir.to_path_buf());
    }
    if collapsed.starts_with('/') {
        let path = PathBuf::from(collapsed.as_ref());
        return path.exists().then_some(path);
    }

    let direct = song_dir.join(collapsed.as_ref());
    if direct.exists() {
        return Some(direct);
    }

    let mut path = song_dir.to_path_buf();
    let mut parts = collapsed
        .split('/')
        .filter(|part| !part.is_empty())
        .peekable();
    while let Some(part) = parts.next() {
        if part == "." {
            continue;
        }
        if part == ".." {
            if !path.pop() {
                return None;
            }
            continue;
        }
        let next = resolve_song_dir_entry_ci(&path, part).or_else(|| {
            let next = path.join(part);
            next.exists().then_some(next)
        })?;
        if parts.peek().is_some() && !next.is_dir() {
            return None;
        }
        path = next;
    }
    Some(path)
}

#[must_use]
pub fn resolve_song_asset_path_like_itg(song_dir: &Path, asset_tag: &str) -> Option<PathBuf> {
    let asset_tag = asset_tag.trim();
    if asset_tag.is_empty() {
        return None;
    }

    let collapsed = collapse_song_asset_path_like_itg(asset_tag);
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.starts_with('/') {
        let path = PathBuf::from(collapsed.as_ref());
        return path.is_file().then_some(path);
    }

    let direct = song_dir.join(collapsed.as_ref());
    if let Ok(meta) = fs::metadata(&direct) {
        return meta.is_file().then_some(direct);
    }

    let mut path = song_dir.to_path_buf();
    let mut parts = collapsed
        .split('/')
        .filter(|part| !part.is_empty())
        .peekable();
    while let Some(part) = parts.next() {
        if part == "." {
            continue;
        }
        if part == ".." {
            if !path.pop() {
                return None;
            }
            continue;
        }
        let next = resolve_song_dir_entry_ci(&path, part).or_else(|| {
            let next = path.join(part);
            next.exists().then_some(next)
        })?;
        if parts.peek().is_some() && !next.is_dir() {
            return None;
        }
        path = next;
    }
    path.is_file().then_some(path)
}

#[must_use]
pub fn resolve_dir_default_lua_like_itg(dir: &Path) -> Option<PathBuf> {
    resolve_song_dir_entry_ci(dir, "default.lua")
        .filter(|path| path.is_file())
        .or_else(|| {
            let direct = dir.join("default.lua");
            direct.is_file().then_some(direct)
        })
}

#[must_use]
pub fn list_song_dir_rel_entries(song_dir: &Path) -> Vec<String> {
    let mut dirs = vec![song_dir.to_path_buf()];
    let mut entries = Vec::new();
    while let Some(mut path) = dirs.pop() {
        let Ok(read_dir) = fs::read_dir(&path) else {
            continue;
        };
        for entry in read_dir.flatten() {
            // Reuse one full-path buffer for siblings. DirEntry already knows
            // ordinary entry types; symlinks and unavailable types still use
            // target-following metadata, as the previous Path queries did.
            path.push(entry.file_name());
            let file_type = match entry.file_type() {
                Ok(kind) if !kind.is_symlink() => Some(kind),
                _ => fs::metadata(&path).ok().map(|meta| meta.file_type()),
            };
            if let Some(kind) = file_type {
                if (kind.is_dir() || kind.is_file())
                    && let Ok(rel) = path.strip_prefix(song_dir)
                {
                    entries.push(rel.to_string_lossy().replace('\\', "/"));
                    if kind.is_dir() {
                        dirs.push(path.clone());
                    }
                }
            }
            path.pop();
        }
    }
    entries.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    entries
}

#[must_use]
pub fn path_uses_lua_like_itg(path: &Path) -> bool {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lua") || ext.eq_ignore_ascii_case("xml"))
    {
        return true;
    }
    path.is_dir() && (resolve_dir_default_lua_like_itg(path).is_some() || resolve_dir_default_xml(path).is_some())
}

pub(crate) fn resolve_dir_default_xml(dir: &Path) -> Option<PathBuf> {
    resolve_song_path_like_itg(dir, "default.xml").filter(|path| path.is_file())
}

#[must_use]
pub fn song_lua_entry_path_like_itg(path: PathBuf) -> PathBuf {
    if path.is_dir() {
        resolve_dir_default_lua_like_itg(&path)
            .or_else(|| resolve_dir_default_xml(&path))
            .unwrap_or_else(|| path.join("default.lua"))
    } else {
        path
    }
}

#[must_use]
pub fn resolve_foreground_media_dir(dir: &Path) -> Option<PathBuf> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return None;
    };
    let mut best: Option<(u8, PathBuf)> = None;
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(rank) = foreground_media_ext_rank(&path) else {
            continue;
        };
        if !song_asset_entry_is_file(&entry, &path) {
            continue;
        }
        if best.as_ref().is_none_or(|(best_rank, best_path)| {
            foreground_media_candidate_cmp(rank, &path, *best_rank, best_path).is_lt()
        }) {
            best = Some((rank, path));
        }
    }
    best.map(|(_, path)| path)
}

#[inline]
fn foreground_media_candidate_cmp(
    left_rank: u8,
    left_path: &Path,
    right_rank: u8,
    right_path: &Path,
) -> Ordering {
    left_rank.cmp(&right_rank).then_with(|| {
        let left = left_path
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default();
        let right = right_path
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default();
        left.bytes()
            .map(|byte| byte.to_ascii_lowercase())
            .cmp(right.bytes().map(|byte| byte.to_ascii_lowercase()))
    })
}

#[must_use]
pub fn resolve_foreground_media_path(song_dir: &Path, target: &str) -> Option<PathBuf> {
    let path = resolve_song_path_like_itg(song_dir, target)?;
    if path_uses_lua_like_itg(&path) {
        return None;
    }
    if path.is_dir() {
        return resolve_foreground_media_dir(&path);
    }
    foreground_media_ext_rank(&path).is_some().then_some(path)
}

#[must_use]
pub fn foreground_media_ext_rank(path: &Path) -> Option<u8> {
    let ext = path.extension()?.to_str()?;
    if extension_matches(ext, &BGCHANGE_MOVIE_EXTENSIONS) {
        Some(0)
    } else {
        SONG_ART_EXTENSIONS
            .iter()
            .position(|candidate| ext.eq_ignore_ascii_case(candidate))
            .map(|index| index as u8 + 1)
    }
}

#[inline]
pub(crate) fn is_bgchange_movie_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && extension_matches(ext, &BGCHANGE_MOVIE_EXTENSIONS))
}

#[must_use]
pub fn is_bgchange_movie_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| extension_matches(ext, &BGCHANGE_MOVIE_EXTENSIONS))
}

#[must_use]
pub fn random_movie_paths_for_song(song: &SongData, roots: &[PathBuf]) -> Vec<PathBuf> {
    let group = song_group_name(song);
    let genre_whitelist = group
        .as_deref()
        .filter(|_| !song.genre.trim().is_empty())
        .and_then(|group| {
            roots
                .iter()
                .find_map(|root| genre_movie_whitelist(&root.join(group), &song.genre))
        });

    for root in roots {
        if let Some(group) = group.as_deref() {
            let paths = filtered_random_movie_paths(&root.join(group), genre_whitelist.as_ref());
            if !paths.is_empty() {
                return paths;
            }
        }
        let paths = filtered_random_movie_paths(root, genre_whitelist.as_ref());
        if !paths.is_empty() {
            return paths;
        }
    }
    Vec::new()
}

fn filtered_random_movie_paths(dir: &Path, whitelist: Option<&HashSet<String>>) -> Vec<PathBuf> {
    let paths = list_random_movie_paths(dir);
    let Some(whitelist) = whitelist else {
        return paths;
    };
    retain_whitelisted_random_movies(paths, whitelist)
}

#[inline]
fn random_movie_is_whitelisted(path: &Path, whitelist: &HashSet<String>) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| whitelist.contains(name))
}

fn retain_whitelisted_random_movies(
    mut paths: Vec<PathBuf>,
    whitelist: &HashSet<String>,
) -> Vec<PathBuf> {
    if paths
        .iter()
        .any(|path| random_movie_is_whitelisted(path, whitelist))
    {
        paths.retain(|path| random_movie_is_whitelisted(path, whitelist));
    }
    paths
}

fn list_random_movie_paths(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            (!is_mac_resource_fork(&path)
                && is_bgchange_movie_path(&path)
                && song_asset_entry_is_file(&entry, &path))
            .then_some(path)
        })
        .collect::<Vec<_>>();
    paths.sort_by(|left, right| random_movie_path_cmp(left, right));
    paths
}

#[inline]
fn random_movie_path_cmp(left: &Path, right: &Path) -> Ordering {
    match (left.file_name(), right.file_name()) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => {
            let left = left.to_string_lossy();
            let right = right.to_string_lossy();
            left.bytes()
                .map(|byte| byte.to_ascii_lowercase())
                .cmp(right.bytes().map(|byte| byte.to_ascii_lowercase()))
        }
    }
}

fn song_group_name(song: &SongData) -> Option<String> {
    song.simfile_path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn genre_movie_whitelist(group_dir: &Path, genre: &str) -> Option<HashSet<String>> {
    let path = group_dir.join(BACKGROUND_MAPPING_FILE);
    genre_whitelist_from_text(&fs::read_to_string(path).ok()?, genre)
}

fn genre_whitelist_from_text(text: &str, genre: &str) -> Option<HashSet<String>> {
    let genre_section = find_ini_value(text, "GenreToSection", genre.trim())?.trim();
    let out = ini_section_keys(text, genre_section);
    (!out.is_empty()).then_some(out)
}

fn find_ini_value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut in_section = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line[1..line.len() - 1].trim() == section;
            continue;
        }
        if in_section
            && let Some((candidate, value)) = line.split_once('=')
            && candidate.trim().eq_ignore_ascii_case(key)
        {
            return Some(value.trim());
        }
    }
    None
}

fn ini_section_keys(text: &str, section: &str) -> HashSet<String> {
    let mut in_section = false;
    let mut keys = HashSet::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line[1..line.len() - 1].trim() == section;
            continue;
        }
        if in_section && let Some((key, _)) = line.split_once('=') {
            let key = key.trim();
            if !key.is_empty() {
                keys.insert(key.to_owned());
            }
        }
    }
    keys
}

#[inline]
pub(crate) fn is_song_art_image_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && extension_matches(ext, &SONG_ART_EXTENSIONS))
}

#[must_use]
pub fn is_song_art_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| extension_matches(ext, &SONG_ART_EXTENSIONS))
}

#[must_use]
pub fn is_mac_resource_fork(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"._"))
}

#[must_use]
pub fn song_art_file_key(path: &Path) -> String {
    let path = path.to_string_lossy();
    let mut key = String::with_capacity(path.len());
    key.extend(path.chars().map(|ch| match ch {
        '\\' => '/',
        _ => ch.to_ascii_lowercase(),
    }));
    key
}

#[must_use]
pub fn song_art_file_stem(path: &Path) -> Option<String> {
    Some(path.file_stem()?.to_string_lossy().to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_chart::SongBackgroundChange;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn collapses_relative_song_asset_paths() {
        assert_eq!(collapse_song_asset_path("a//b/./c"), "a/b/c");
        assert_eq!(collapse_song_asset_path("a/b/../c"), "a/c");
        assert_eq!(collapse_song_asset_path("../a/./b"), "../a/b");
    }

    #[test]
    fn collapses_rooted_song_asset_paths() {
        assert_eq!(collapse_song_asset_path("/a/../b"), "/b");
        assert_eq!(collapse_song_asset_path("/../b"), "/../b");
        assert_eq!(collapse_song_asset_path("/."), "/");
        assert_eq!(collapse_song_asset_path("/a/b/../../.."), "/..");
        assert_eq!(collapse_song_asset_path("a/../../b"), "../b");
    }

    #[test]
    fn ranks_foreground_media_by_itg_preference() {
        assert_eq!(foreground_media_ext_rank(Path::new("clip.MP4")), Some(0));
        assert_eq!(foreground_media_ext_rank(Path::new("image.png")), Some(1));
        assert_eq!(foreground_media_ext_rank(Path::new("image.jpeg")), Some(3));
        assert_eq!(foreground_media_ext_rank(Path::new("image.BMP")), Some(5));
        assert_eq!(foreground_media_ext_rank(Path::new("notes.txt")), None);
        assert_eq!(foreground_media_ext_rank(Path::new("legacy.m2v")), None);
    }

    #[test]
    fn identifies_bgchange_movies() {
        assert!(is_bgchange_movie_path(Path::new("movie.mpg")));
        assert!(is_bgchange_movie_path(Path::new("movie.WEBM")));
        assert!(!is_bgchange_movie_path(Path::new("still.png")));
    }

    #[test]
    fn identifies_art_images_and_resource_forks() {
        assert!(is_song_art_image(Path::new("banner.JPG")));
        assert!(!is_song_art_image(Path::new("music.ogg")));
        assert!(is_mac_resource_fork(Path::new("._banner.png")));
        assert!(!is_mac_resource_fork(Path::new("banner.png")));
    }

    #[test]
    fn normalizes_song_art_keys_and_stems() {
        let path = PathBuf::from("Visuals").join("Banner.PNG");
        assert_eq!(song_art_file_key(&path), "visuals/banner.png");
        assert_eq!(song_art_file_stem(&path), Some("banner".to_string()));
    }

    #[test]
    fn normalizes_song_art_keys_across_path_styles() {
        let cases = [
            ("Visuals/Banner.PNG", "visuals/banner.png"),
            (r"Visuals\Pack\BANNER.JpG", "visuals/pack/banner.jpg"),
            ("already/lower.png", "already/lower.png"),
            ("MIXED\\slashes/Art.BMP", "mixed/slashes/art.bmp"),
            ("\u{00c9}t\u{00e9}/ART.PNG", "\u{00c9}t\u{00e9}/art.png"),
            ("", ""),
        ];

        for (path, expected) in cases {
            let path = Path::new(path);
            let actual = song_art_file_key(path);
            assert_eq!(actual, expected, "case: {path:?}");
        }
    }

    #[test]
    fn resolves_song_paths_case_insensitively() {
        let root = test_dir("case-paths");
        let song_dir = root.join("Song");
        let nested = song_dir.join("Visuals").join("Intro");
        fs::create_dir_all(&nested).unwrap();
        let target = nested.join("Movie.MP4");
        fs::write(&target, b"movie").unwrap();

        let resolved = resolve_song_path_like_itg(&song_dir, "visuals\\intro\\movie.mp4").unwrap();
        assert_eq!(
            fs::canonicalize(resolved).unwrap(),
            fs::canonicalize(&target).unwrap()
        );
        let resolved =
            resolve_song_asset_path_like_itg(&song_dir, "./Visuals/../Visuals/Intro/Movie.MP4")
                .unwrap();
        assert_eq!(
            fs::canonicalize(resolved).unwrap(),
            fs::canonicalize(target).unwrap()
        );
        assert!(resolve_song_asset_path_like_itg(&song_dir, "Visuals").is_none());
    }

    #[test]
    fn resolves_default_lua_case_insensitively() {
        let root = test_dir("default-lua");
        let dir = root.join("Visuals");
        fs::create_dir_all(&dir).unwrap();
        let default_lua = dir.join("Default.lua");
        fs::write(&default_lua, b"return Def.ActorFrame{}").unwrap();

        assert_eq!(resolve_dir_default_lua_like_itg(&dir), Some(default_lua));
    }

    #[test]
    fn lists_song_dir_entries_by_longest_first() {
        let root = test_dir("entries");
        let song_dir = root.join("Song");
        fs::create_dir_all(song_dir.join("BG").join("Layer")).unwrap();
        fs::write(song_dir.join("BG").join("Layer").join("flash.lua"), b"lua").unwrap();
        fs::write(song_dir.join("banner.png"), b"png").unwrap();

        let entries = list_song_dir_rel_entries(&song_dir);

        assert_eq!(
            entries,
            vec![
                "BG/Layer/flash.lua".to_string(),
                "banner.png".to_string(),
                "BG/Layer".to_string(),
                "BG".to_string(),
            ]
        );
    }

    #[test]
    fn random_movie_paths_prefer_group_and_genre_whitelist() {
        let root = test_dir("random-movies-group-genre");
        let movies = root.join("RandomMovies");
        let group = movies.join("Pack");
        fs::create_dir_all(&group).unwrap();
        let ambient = group.join("ambient.mp4");
        let bright = group.join("bright.ogv");
        let root_movie = movies.join("root.mp4");
        fs::write(&ambient, b"movie").unwrap();
        fs::write(&bright, b"movie").unwrap();
        fs::write(&root_movie, b"movie").unwrap();
        fs::write(group.join("._fork.mp4"), b"fork").unwrap();
        fs::write(
            group.join(BACKGROUND_MAPPING_FILE),
            "\
[GenreToSection]
Tech=Bright

[Bright]
bright.ogv=1
",
        )
        .unwrap();
        let song = test_song(
            root.join("Songs")
                .join("Pack")
                .join("Song")
                .join("song.ssc"),
            "tech",
        );

        let paths = random_movie_paths_for_song(&song, &[movies]);

        assert_eq!(paths, vec![bright]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn genre_whitelist_supports_forward_and_repeated_sections() {
        let text = "\
[Bright]
first.mp4=1

[GenreToSection]
Tech=Bright

[Bright]
second.ogv=1
";

        assert_eq!(
            genre_whitelist_from_text(text, "tech"),
            Some(HashSet::from([
                "first.mp4".to_string(),
                "second.ogv".to_string(),
            ]))
        );
    }

    #[test]
    fn movie_whitelist_retains_matches_in_order_or_reuses_fallback() {
        let paths = vec![
            PathBuf::from("alpha.mp4"),
            PathBuf::from("bright.ogv"),
            PathBuf::from("clip.webm"),
        ];
        let selected = HashSet::from(["bright.ogv".to_string(), "clip.webm".to_string()]);
        let missing = HashSet::from(["missing.mp4".to_string()]);

        assert_eq!(
            retain_whitelisted_random_movies(paths.clone(), &selected),
            vec![PathBuf::from("bright.ogv"), PathBuf::from("clip.webm")]
        );
        assert_eq!(
            retain_whitelisted_random_movies(paths.clone(), &missing),
            paths
        );
    }

    #[test]
    fn random_movie_paths_fall_back_to_root_movies() {
        let root = test_dir("random-movies-root");
        let movies = root.join("RandomMovies");
        fs::create_dir_all(&movies).unwrap();
        let alpha = movies.join("Alpha.MP4");
        let clip = movies.join("clip.webm");
        fs::write(&alpha, b"movie").unwrap();
        fs::write(&clip, b"movie").unwrap();
        fs::write(movies.join("still.png"), b"png").unwrap();
        let song = test_song(
            root.join("Songs")
                .join("MissingPack")
                .join("Song")
                .join("song.ssc"),
            "",
        );

        let paths = random_movie_paths_for_song(&song, &[movies]);

        assert_eq!(paths, vec![alpha, clip]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn detects_lua_paths_and_resolves_entry_path() {
        let root = test_dir("lua-entry");
        let dir = root.join("Visuals");
        fs::create_dir_all(&dir).unwrap();
        let default_lua = dir.join("Default.lua");
        fs::write(&default_lua, b"return Def.ActorFrame{}").unwrap();
        let direct_lua = root.join("effect.lua");
        fs::write(&direct_lua, b"lua").unwrap();

        assert!(path_uses_lua_like_itg(&dir));
        assert!(path_uses_lua_like_itg(&direct_lua));
        assert_eq!(song_lua_entry_path_like_itg(dir), default_lua);
        assert_eq!(song_lua_entry_path_like_itg(direct_lua.clone()), direct_lua);
    }

    #[test]
    fn resolves_foreground_media_by_rank_and_skips_lua_dirs() {
        let root = test_dir("fg-media");
        let song_dir = root.join("Song");
        let media_dir = song_dir.join("Visuals");
        fs::create_dir_all(&media_dir).unwrap();
        fs::write(media_dir.join("still.png"), b"png").unwrap();
        let movie = media_dir.join("alpha.MP4");
        fs::write(&movie, b"mp4").unwrap();
        fs::write(media_dir.join("clip.mp4"), b"mp4").unwrap();

        assert_eq!(
            resolve_foreground_media_dir(&media_dir),
            Some(movie.clone())
        );
        assert_eq!(
            resolve_foreground_media_path(&song_dir, "Visuals"),
            Some(movie)
        );

        let lua_dir = song_dir.join("LuaVisuals");
        fs::create_dir_all(&lua_dir).unwrap();
        fs::write(lua_dir.join("default.lua"), b"lua").unwrap();
        fs::write(lua_dir.join("fallback.png"), b"png").unwrap();

        assert!(resolve_foreground_media_path(&song_dir, "LuaVisuals").is_none());
    }

    fn test_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "deadsync-simfile-media-{name}-{}-{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_song(simfile_path: PathBuf, genre: &str) -> SongData {
        SongData {
            simfile_path,
            title: String::new(),
            subtitle: String::new(),
            translit_title: String::new(),
            translit_subtitle: String::new(),
            artist: String::new(),
            translit_artist: String::new(),
            genre: genre.to_string(),
            banner_path: None,
            background_path: None,
            background_changes: Vec::<SongBackgroundChange>::new(),
            background_layer2_changes: Vec::new(),
            foreground_changes: Vec::new(),
            background_lua_changes: Vec::new(),
            foreground_lua_changes: Vec::new(),
            has_lua: false,
            cdtitle_path: None,
            music_path: None,
            display_bpm: String::new(),
            offset: 0.0,
            sample_start: None,
            sample_length: None,
            min_bpm: 0.0,
            max_bpm: 0.0,
            normalized_bpms: String::new(),
            song_timing: None,
            music_length_seconds: 0.0,
            first_second: 0.0,
            total_length_seconds: 0,
            precise_last_second_seconds: 0.0,
            precise_note_first_second_seconds: None,
            precise_note_last_second_seconds: None,
            last_second_hint: 0.0,
            charts: Vec::new(),
        }
    }
}
