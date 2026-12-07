use deadlib_log::warn;
use deadlib_collection::SmallVec;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::{
    NoteAnimPart, NoteColorType, NoteDisplayMetrics, NotePartTextureTranslate, Style,
    actor::ITG_ARG0_TOKEN,
    lua::itg_quoted_strings,
    script::{parse_script_float, parse_script_int},
};

mod folded_key;
mod ini;

use folded_key::{FoldedKey, KeyParts};
pub use ini::IniData;

const MAX_FALLBACK_DEPTH: usize = 20;
const MAX_REDIR_DEPTH: usize = 100;
const DEFAULT_SKIN_NAME: &str = "default";
const DEFAULT_SKIN_CANDIDATES: &[&str] = &[DEFAULT_SKIN_NAME, "cel"];
// Covers normal ITG button/element prefixes while retaining heap spill for
// unusually long third-party names.
const INLINE_PATH_PREFIX_BYTES: usize = 64;

type ItgPathPrefixBytes = SmallVec<[u8; INLINE_PATH_PREFIX_BYTES]>;

type PathLookupCache = HashMap<FoldedKey<2>, Option<PathBuf>>;
type NoteskinDataCache = Vec<(FoldedKey<3>, Arc<NoteskinData>)>;
// Small catalogs favor a length/equality scan over ordered byte comparisons.
const LINEAR_SKIN_CACHE_LIMIT: usize = 24;

static CHILD_DIR_CACHE: OnceLock<Mutex<PathLookupCache>> = OnceLock::new();
// Transition/worker-owned source lookups, partitioned by any file / PNG only.
// Mutexes protect lookup/insert; directory I/O runs outside the locks. Both hits
// and misses live until clear_lookup_caches at a source or screen transition.
// Capacity is the encountered directory/prefix set; there is no frame-time
// insertion or eviction. Clearing drops paths and logs entry counts. A hit is
// one borrowed hash lookup and a path clone; a cold lookup scans one directory.
static FILE_PREFIX_CACHE: OnceLock<[Mutex<PathLookupCache>; 2]> = OnceLock::new();
/// Process-wide noteskin source cache owned by transition/worker callers.
///
/// A mutex serializes the short lookup/insert critical sections; file loading
/// happens after releasing it. Entries live for the session until an explicit
/// source-change clear and are bounded by encountered root/game/skin tuples.
/// Player Options and gameplay transitions warm the cache. A miss performs
/// synchronous INI and directory I/O, so callers must not miss on gameplay
/// frames. There is no incremental eviction: clearing happens at transition
/// boundaries and drops `Arc`s in the clearing caller. Load errors and existing
/// warnings instrument misses. A warm hit performs one lock and searches the
/// compact key index without allocating normalized game or skin strings.
static NOTESKIN_DATA_CACHE: OnceLock<Mutex<NoteskinDataCache>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItgSkinCacheKey {
    num_cols: usize,
    num_players: usize,
    skin: String,
}

struct ItgSkinCacheKeyRef<'a> {
    num_cols: usize,
    num_players: usize,
    skin: &'a str,
}

impl<'a> ItgSkinCacheKeyRef<'a> {
    fn new(style: &Style, skin: &'a str) -> Self {
        Self {
            num_cols: style.num_cols,
            num_players: style.num_players,
            skin: normalized_skin_ref(skin),
        }
    }
}

impl ItgSkinCacheKey {
    #[inline]
    fn compare(&self, query: &ItgSkinCacheKeyRef<'_>) -> Ordering {
        (self.num_cols, self.num_players, self.skin.len())
            .cmp(&(query.num_cols, query.num_players, query.skin.len()))
            .then_with(|| {
                self.skin
                    .bytes()
                    .cmp(query.skin.bytes().map(|byte| byte.to_ascii_lowercase()))
            })
    }
}

impl Hash for ItgSkinCacheKeyRef<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.num_cols.hash(state);
        self.num_players.hash(state);
        // Hash folded blocks without allocating a normalized query string.
        // Keep the same block boundaries for owned and borrowed keys.
        for chunk in self.skin.as_bytes().chunks(32) {
            let mut folded = [0; 32];
            folded[..chunk.len()].copy_from_slice(chunk);
            folded[..chunk.len()].make_ascii_lowercase();
            state.write(&folded[..chunk.len()]);
        }
        state.write_u8(0xff);
    }
}

impl Hash for ItgSkinCacheKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        ItgSkinCacheKeyRef {
            num_cols: self.num_cols,
            num_players: self.num_players,
            skin: &self.skin,
        }
        .hash(state);
    }
}

/// Process-wide lookup index for caller-owned noteskin runtimes.
///
/// The mutex makes lookup thread-safe, but entries are weak so the index never
/// extends a runtime beyond its owner. The bounded Player Options service
/// populates it on a worker; gameplay loads its resolved skins before the song.
/// The touched-key count is bounded by installed skins times encountered play
/// styles and is cleared after source changes. A miss loads synchronously and
/// therefore must stay on workers or transition paths, never a live frame. There is no eviction or destruction
/// work here: the last owning `Arc` drops the runtime in that owner's context.
/// Existing loader warnings provide miss-failure instrumentation. The sorted
/// index compares style and name length before looking at case-insensitive
/// name bytes. Insertion moves entries only when loading a new key.
pub struct ItgSkinRuntimeCache<T> {
    entries: Mutex<Vec<(ItgSkinCacheKey, Weak<T>)>>,
}

#[derive(Debug, Clone)]
pub struct LoadedItgSkin<T> {
    pub skin: String,
    pub value: T,
    pub used_default_fallback: bool,
}

impl<T> Default for ItgSkinRuntimeCache<T> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
        }
    }
}

impl<T> ItgSkinRuntimeCache<T> {
    /// Borrow an existing full runtime without constructing one on a cache miss.
    pub fn get(&self, style: &Style, skin: &str) -> Option<Arc<T>> {
        let query = ItgSkinCacheKeyRef::new(style, skin);
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let index = if entries.len() <= LINEAR_SKIN_CACHE_LIMIT {
            entries.iter().position(|(key, _)| {
                key.num_cols == query.num_cols
                    && key.num_players == query.num_players
                    && key.skin.eq_ignore_ascii_case(query.skin)
            })?
        } else {
            entries
                .binary_search_by(|(key, _)| key.compare(&query))
                .ok()?
        };
        entries[index].1.upgrade()
    }

    pub fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    pub fn get_or_load<F>(&self, style: &Style, skin: &str, load: F) -> Result<Arc<T>, String>
    where
        F: FnOnce() -> Result<T, String>,
    {
        if let Some(cached) = self.get(style, skin) {
            return Ok(cached);
        }

        let loaded = Arc::new(load()?);
        let query = ItgSkinCacheKeyRef::new(style, skin);
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match entries.binary_search_by(|(key, _)| key.compare(&query)) {
            Ok(index) => {
                if let Some(cached) = entries[index].1.upgrade() {
                    return Ok(cached);
                }
                entries[index].1 = Arc::downgrade(&loaded);
            }
            Err(index) => entries.insert(
                index,
                (itg_skin_cache_key(style, skin), Arc::downgrade(&loaded)),
            ),
        }
        Ok(loaded)
    }
}

pub fn clear_lookup_caches() {
    if let Some(cache) = CHILD_DIR_CACHE.get() {
        cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
    if let Some(caches) = FILE_PREFIX_CACHE.get() {
        for cache in caches {
            let mut cache = cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            deadlib_log::debug!("Clearing {} noteskin path lookups", cache.len());
            cache.clear();
        }
    }
}

pub fn clear_data_cache() {
    if let Some(cache) = NOTESKIN_DATA_CACHE.get() {
        cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

#[inline(always)]
#[must_use]
pub const fn button_for_col(num_cols: usize, col: usize) -> &'static str {
    if matches!(num_cols, 5 | 10) {
        match col % 5 {
            0 => "DownLeft",
            1 => "UpLeft",
            2 => "Center",
            3 => "UpRight",
            _ => "DownRight",
        }
    } else {
        match col % 4 {
            0 => "Left",
            1 => "Down",
            2 => "Up",
            _ => "Right",
        }
    }
}

#[must_use]
pub fn down_col(num_cols: usize) -> usize {
    (0..num_cols)
        .find(|&col| {
            button_for_col(num_cols, col).eq_ignore_ascii_case(if matches!(num_cols, 5 | 10) {
                "Center"
            } else {
                "Down"
            })
        })
        .unwrap_or(0)
}

#[must_use]
pub fn normalized_game_name(game: &str) -> String {
    game.trim().to_ascii_lowercase()
}

fn normalized_skin_ref(skin: &str) -> &str {
    let skin = skin.trim();
    if skin.is_empty() {
        DEFAULT_SKIN_NAME
    } else {
        skin
    }
}

#[must_use]
pub fn normalized_skin_name(skin: &str) -> String {
    normalized_skin_ref(skin).to_ascii_lowercase()
}

#[must_use]
pub fn skin_name_is_default(skin: &str) -> bool {
    normalized_skin_ref(skin).eq_ignore_ascii_case(DEFAULT_SKIN_NAME)
}

#[must_use]
pub const fn default_skin_name() -> &'static str {
    DEFAULT_SKIN_NAME
}

#[must_use]
pub const fn default_skin_candidates() -> &'static [&'static str] {
    DEFAULT_SKIN_CANDIDATES
}

#[inline(always)]
#[must_use]
pub fn itg_skin_cache_key(style: &Style, skin: &str) -> ItgSkinCacheKey {
    ItgSkinCacheKey {
        num_cols: style.num_cols,
        num_players: style.num_players,
        skin: normalized_skin_name(skin),
    }
}

enum ItgPathPrefix<'a> {
    Borrowed(&'a str),
    Inline(ItgPathPrefixBytes),
}

impl ItgPathPrefix<'_> {
    fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(value) => value,
            Self::Inline(value) => std::str::from_utf8(value)
                .expect("ITG path prefixes concatenate valid UTF-8 strings"),
        }
    }
}

fn joined_path_prefix(first: &str, second: &str) -> ItgPathPrefixBytes {
    let mut prefix = ItgPathPrefixBytes::with_capacity(first.len() + 1 + second.len());
    prefix.extend_from_slice(first.as_bytes());
    prefix.push(b' ');
    prefix.extend_from_slice(second.as_bytes());
    prefix
}

fn itg_path_prefix<'a>(button: &'a str, element: &'a str) -> ItgPathPrefix<'a> {
    if button.is_empty() {
        ItgPathPrefix::Borrowed(element)
    } else if element.is_empty() {
        ItgPathPrefix::Borrowed(button)
    } else {
        ItgPathPrefix::Inline(joined_path_prefix(button, element))
    }
}

fn itg_fallback_path_prefix(element: &str) -> ItgPathPrefix<'_> {
    ItgPathPrefix::Inline(joined_path_prefix("Fallback", element))
}

#[derive(Debug, Clone)]
pub struct NoteskinData {
    pub name: String,
    pub metrics: IniData,
    pub search_dirs: Vec<PathBuf>,
    /// Selected pack files; resolved once at the screen/song load boundary.
    pub overrides: Vec<(PathBuf, PathBuf)>,
}

impl NoteskinData {
    pub fn override_path(&self, path: PathBuf) -> PathBuf {
        if let Some((_, replacement)) = self.overrides.iter().find(|(base, _)| *base == path) {
            replacement.clone()
        } else {
            path
        }
    }
    #[must_use]
    pub fn get_metric(&self, button: &str, value: &str) -> Option<&str> {
        self.metrics
            .get(button, value)
            .or_else(|| self.metrics.get("notedisplay", value))
    }

    #[must_use]
    pub fn resolve_path(&self, button: &str, element: &str) -> Option<PathBuf> {
        let mut path = self.resolve_path_once(button, element)?;

        for _ in 0..MAX_REDIR_DEPTH {
            if !is_redir(&path) {
                return Some(self.override_path(path));
            }

            let target = fs::read_to_string(&path).ok()?;
            let target = target.trim();
            if target.is_empty() {
                warn!("noteskin redirect '{}' was empty", path.display());
                return None;
            }

            let Some(next) = self.resolve_file_from_search_dirs(target) else {
                warn!(
                    "noteskin redirect '{}' -> '{}' did not resolve",
                    path.display(),
                    target
                );
                return None;
            };
            path = next;
        }

        warn!("noteskin redirect depth exceeded while resolving '{button} {element}'");
        None
    }

    fn resolve_path_once(&self, button: &str, element: &str) -> Option<PathBuf> {
        let prefix = itg_path_prefix(button, element);

        if let Some(path) = self.resolve_file_from_search_dirs(prefix.as_str()) {
            return Some(path);
        }

        if button.is_empty() {
            return None;
        }

        let fallback = itg_fallback_path_prefix(element);
        self.resolve_file_from_search_dirs(fallback.as_str())
    }

    fn resolve_file_from_search_dirs(&self, prefix: &str) -> Option<PathBuf> {
        for dir in &self.search_dirs {
            if let Some(path) = find_file_with_prefix(dir, prefix, false) {
                return Some(path);
            }
        }
        None
    }
}

#[must_use]
pub fn find_texture_with_prefix(data: &NoteskinData, prefix: &str) -> Option<PathBuf> {
    for dir in &data.search_dirs {
        if let Some(path) = find_file_with_prefix(dir, prefix, true) {
            return Some(data.override_path(path));
        }
    }
    None
}

#[must_use]
pub fn texture_key_for_path(
    asset_relative_path: Option<&Path>,
    path: &Path,
    path_is_file: bool,
) -> Option<String> {
    let key_path = if let Some(rel) = asset_relative_path {
        rel
    } else if path_is_file {
        path
    } else {
        return None;
    };
    let mut key = key_path.to_string_lossy().replace('\\', "/");
    if !path.is_absolute() {
        while key.starts_with('/') {
            key.remove(0);
        }
    }
    Some(key)
}

fn parse_lua_quoted_ref(raw: &str) -> Option<&str> {
    let trimmed = raw
        .trim()
        .trim_end_matches(',')
        .trim_end_matches(';')
        .trim();
    if trimmed.len() < 2 {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let quote = bytes[0];
    if (quote != b'"' && quote != b'\'') || bytes[trimmed.len() - 1] != quote {
        return None;
    }
    Some(&trimmed[1..trimmed.len() - 1])
}

pub fn resolve_texture_expr(
    data: &NoteskinData,
    expr: &str,
    arg0_path: Option<&Path>,
) -> Option<PathBuf> {
    let value = expr.trim();
    if value == ITG_ARG0_TOKEN {
        return arg0_path.map(Path::to_path_buf);
    }
    if value.starts_with("NOTESKIN:GetPath(") {
        let mut args = itg_quoted_strings(value);
        if let Some(first) = args.next() {
            if let Some(second) = args.next() {
                return data
                    .resolve_path(first, second)
                    .or_else(|| data.resolve_path("", second));
            }
            return data
                .resolve_path(first, "")
                .or_else(|| data.resolve_path("", first));
        }
    }
    let name = parse_lua_quoted_ref(value).unwrap_or(value);
    data.resolve_path(name, "")
        .or_else(|| data.resolve_path("", name))
        .or_else(|| {
            if value == "..." {
                arg0_path.map(Path::to_path_buf)
            } else {
                None
            }
        })
}

#[must_use]
pub fn discover_skins(roots: &[PathBuf], game: &str) -> Vec<String> {
    let game = normalized_game_name(game);
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for root in roots {
        let game_dir = root.join(&game);
        let Ok(entries) = fs::read_dir(&game_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.is_empty() || name == "common" || name.starts_with('.') {
                continue;
            }
            let dir = entry.path();
            if noteskin_dir_has_itg_files(&dir) && seen.insert(name.clone()) {
                found.push(name);
            }
        }
    }
    order_discovered_skins(found)
}

fn noteskin_dir_has_itg_files(dir: &Path) -> bool {
    dir.join("NoteSkin.lua").is_file()
        || dir.join("metrics.ini").is_file()
        || fs::read_dir(dir)
            .ok()
            .and_then(|mut entries| entries.next())
            .is_some()
}

fn order_discovered_skins(mut found: Vec<String>) -> Vec<String> {
    found.sort();
    let mut ordered = Vec::with_capacity(found.len().max(2));
    for preferred in default_skin_candidates() {
        if let Some(pos) = found.iter().position(|skin| skin == preferred) {
            ordered.push(found.remove(pos));
        }
    }
    ordered.extend(found);
    if ordered.is_empty() {
        default_skin_candidates()
            .iter()
            .map(std::string::ToString::to_string)
            .collect()
    } else {
        ordered
    }
}

pub fn load_itg_default_from_roots<T, F>(
    roots: &[PathBuf],
    game: &str,
    mut load: F,
) -> Result<LoadedItgSkin<T>, String>
where
    F: FnMut(&Path, &str, &str) -> Result<T, String>,
{
    for skin in default_skin_candidates() {
        for root in roots {
            if let Ok(value) = load(root, game, skin) {
                return Ok(LoadedItgSkin {
                    skin: (*skin).to_string(),
                    value,
                    used_default_fallback: *skin != default_skin_name(),
                });
            }
        }
    }
    Err(format!(
        "failed to load ITG default noteskin for game '{game}' from any root"
    ))
}

pub fn load_itg_skin_from_roots<T, F>(
    roots: &[PathBuf],
    game: &str,
    skin: &str,
    mut load: F,
) -> Result<LoadedItgSkin<T>, String>
where
    F: FnMut(&Path, &str, &str) -> Result<T, String>,
{
    let requested = normalized_skin_name(skin);
    if skin_name_is_default(&requested) {
        return load_itg_default_from_roots(roots, game, load);
    }

    let mut last_err = format!("noteskin '{game}/{requested}' not found in any root");
    for root in roots {
        match load(root, game, &requested) {
            Ok(value) => {
                return Ok(LoadedItgSkin {
                    skin: requested,
                    value,
                    used_default_fallback: false,
                });
            }
            Err(error) => last_err = error,
        }
    }
    Err(last_err)
}

pub fn load_noteskin_data(root: &Path, game: &str, skin: &str) -> Result<NoteskinData, String> {
    load_skin_data(skin, |name| resolve_skin_dir(root, game, name))
}

/// Resolve a skin directly inside a song, with installed skins as fallbacks.
/// Called only during song loading; nothing is installed or added to the catalog.
pub fn load_song_skin_data(
    song_dir: &Path,
    roots: &[PathBuf],
    game: &str,
    skin: &str,
) -> Result<NoteskinData, String> {
    let requested = normalized_skin_name(skin);
    if skin.trim().is_empty()
        || requested.contains(['/', '\\', ':'])
        || matches!(requested.as_str(), "." | "..")
    {
        return Err("song noteskin must be a directory name".to_string());
    }
    let local = find_child_dir_case_insensitive(song_dir, &requested).ok_or_else(|| {
        format!(
            "song noteskin '{skin}' not found in '{}'",
            song_dir.display()
        )
    })?;
    load_skin_data(&requested, |name| {
        if name == requested {
            Some(local.clone())
        } else {
            roots
                .iter()
                .find_map(|root| resolve_skin_dir(root, game, name))
        }
    })
}

fn load_skin_data(
    skin: &str,
    resolve_dir: impl Fn(&str) -> Option<PathBuf>,
) -> Result<NoteskinData, String> {
    let mut metrics = IniData::default();
    let mut search_dirs = Vec::new();

    let requested = normalized_skin_name(skin);
    let mut current = Cow::Borrowed(requested.as_str());
    let mut loaded_default = false;
    let mut loaded_common = false;
    let mut seen: [Cow<'_, str>; MAX_FALLBACK_DEPTH] = std::array::from_fn(|_| Cow::Borrowed(""));

    for depth in 0..MAX_FALLBACK_DEPTH {
        let Some(dir) = resolve_dir(&current) else {
            return Err(format!(
                "noteskin '{current}' not found while loading '{skin}'"
            ));
        };

        let ini = IniData::parse_file(&dir.join("metrics.ini"))?;
        search_dirs.push(dir);

        if current.eq_ignore_ascii_case("default") {
            loaded_default = true;
        }
        if current.eq_ignore_ascii_case("common") {
            loaded_common = true;
        }

        let next = match ini.get("global", "fallbacknoteskin") {
            Some(value) if !value.trim().is_empty() => {
                Some(Cow::Owned(value.trim().to_ascii_lowercase()))
            }
            _ if !loaded_default => Some(Cow::Borrowed("default")),
            _ if !loaded_common => Some(Cow::Borrowed("common")),
            _ => None,
        };
        metrics.merge_missing_owned(ini);

        // A chain ends before following any fallback it has already visited.
        let Some(next_skin) = next.filter(|next| *next != current && !seen[..depth].contains(next))
        else {
            return Ok(NoteskinData {
                overrides: Vec::new(),
                name: requested,
                metrics,
                search_dirs,
            });
        };
        seen[depth] = current;
        current = next_skin;
    }

    Err(format!(
        "noteskin fallback depth exceeded while loading '{skin}'"
    ))
}

pub fn load_noteskin_data_cached(
    root: &Path,
    game: &str,
    skin: &str,
) -> Result<Arc<NoteskinData>, String> {
    let root_text = root.to_string_lossy();
    let key = [normalized_skin_ref(skin), game.trim(), root_text.as_ref()];
    let cache = NOTESKIN_DATA_CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let cached = {
        let guard = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let index = if guard.len() <= LINEAR_SKIN_CACHE_LIMIT {
            guard.iter().position(|(stored, _)| stored.matches(&key))
        } else {
            guard
                .binary_search_by(|(stored, _)| stored.compare(&key))
                .ok()
        };
        index.map(|index| guard[index].1.clone())
    };
    if let Some(cached) = cached {
        return Ok(cached);
    }

    let loaded = Arc::new(load_noteskin_data(root, game, skin)?);
    let mut guard = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match guard.binary_search_by(|(stored, _)| stored.compare(&key)) {
        Ok(index) => Ok(guard[index].1.clone()),
        Err(index) => {
            guard.insert(index, (FoldedKey::new(key), loaded.clone()));
            Ok(loaded)
        }
    }
}

#[must_use]
pub fn load_noteskin_data_cached_from_roots(
    roots: &[PathBuf],
    game: &str,
    skin: &str,
) -> Option<Arc<NoteskinData>> {
    for root in roots {
        if let Ok(data) = load_noteskin_data_cached(root, game, skin) {
            return Some(data);
        }
    }
    None
}

#[must_use]
pub fn song_lua_noteskin_resolve_path_from_roots(
    roots: &[PathBuf],
    game: &str,
    skin: &str,
    button: &str,
    element: &str,
) -> Option<PathBuf> {
    load_noteskin_data_cached_from_roots(roots, game, skin)?.resolve_path(button, element)
}

pub fn song_lua_noteskin_metric_from_roots(
    roots: &[PathBuf],
    game: &str,
    skin: &str,
    element: &str,
    value: &str,
) -> Option<String> {
    load_noteskin_data_cached_from_roots(roots, game, skin)?
        .get_metric(element, value)
        .map(str::to_string)
}

#[must_use]
pub fn song_lua_noteskin_metric_f_from_roots(
    roots: &[PathBuf],
    game: &str,
    skin: &str,
    element: &str,
    value: &str,
) -> Option<f32> {
    let data = load_noteskin_data_cached_from_roots(roots, game, skin)?;
    data.get_metric(element, value).map(parse_script_float)
}

#[must_use]
pub fn song_lua_noteskin_metric_b_from_roots(
    roots: &[PathBuf],
    game: &str,
    skin: &str,
    element: &str,
    value: &str,
) -> Option<bool> {
    let data = load_noteskin_data_cached_from_roots(roots, game, skin)?;
    data.get_metric(element, value)
        .map(|metric| parse_script_int(metric) != 0)
}

#[must_use]
pub fn song_lua_noteskin_exists_from_roots(roots: &[PathBuf], game: &str, skin: &str) -> bool {
    load_noteskin_data_cached_from_roots(roots, game, skin).is_some()
}

#[must_use]
pub fn song_lua_noteskin_names_from_roots(roots: &[PathBuf], game: &str) -> Vec<String> {
    discover_skins(roots, game)
}

#[derive(Clone, Copy)]
struct NoteMetricKeys {
    length: &'static str,
    vivid: &'static str,
    add_x: &'static str,
    add_y: &'static str,
    spacing_x: &'static str,
    spacing_y: &'static str,
    count: &'static str,
    color_type: &'static str,
}

macro_rules! note_metric_keys {
    ($prefix:literal) => {
        NoteMetricKeys {
            length: concat!($prefix, "AnimationLength"),
            vivid: concat!($prefix, "AnimationIsVivid"),
            add_x: concat!($prefix, "AdditionTextureCoordOffsetX"),
            add_y: concat!($prefix, "AdditionTextureCoordOffsetY"),
            spacing_x: concat!($prefix, "NoteColorTextureCoordSpacingX"),
            spacing_y: concat!($prefix, "NoteColorTextureCoordSpacingY"),
            count: concat!($prefix, "NoteColorCount"),
            color_type: concat!($prefix, "NoteColorType"),
        }
    };
}

const NOTE_METRIC_KEYS: [NoteMetricKeys; NoteAnimPart::RollHead as usize] = [
    note_metric_keys!("TapNote"),
    note_metric_keys!("TapMine"),
    note_metric_keys!("TapLift"),
    note_metric_keys!("TapFake"),
    note_metric_keys!("HoldHead"),
    note_metric_keys!("HoldTopCap"),
    note_metric_keys!("HoldBody"),
    note_metric_keys!("HoldBottomCap"),
    note_metric_keys!("HoldTail"),
];

pub fn note_display_metrics(metrics: &IniData) -> NoteDisplayMetrics {
    let mut out = NoteDisplayMetrics::default();
    let Some(section) = metrics.section("NoteDisplay") else {
        return out;
    };
    let read_bool = |key: &str, default: bool| {
        section
            .get(key)
            .and_then(parse_ini_int)
            .map_or(default, |v| v != 0)
    };
    let read_float = |key: &str, default: f32| {
        section
            .get(key)
            .and_then(parse_ini_float)
            .unwrap_or(default)
    };
    let read_int =
        |key: &str, default: i32| section.get(key).and_then(parse_ini_int).unwrap_or(default);

    out.draw_hold_head_for_taps_on_same_row = read_bool(
        "DrawHoldHeadForTapsOnSameRow",
        out.draw_hold_head_for_taps_on_same_row,
    );
    out.draw_roll_head_for_taps_on_same_row = read_bool(
        "DrawRollHeadForTapsOnSameRow",
        out.draw_roll_head_for_taps_on_same_row,
    );
    out.tap_hold_roll_on_row_means_hold = read_bool(
        "TapHoldRollOnRowMeansHold",
        out.tap_hold_roll_on_row_means_hold,
    );
    out.hold_head_is_above_wavy_parts = read_bool(
        "HoldHeadIsAboveWavyParts",
        out.hold_head_is_above_wavy_parts,
    );
    out.hold_tail_is_above_wavy_parts = read_bool(
        "HoldTailIsAboveWavyParts",
        out.hold_tail_is_above_wavy_parts,
    );
    out.start_drawing_hold_body_offset_from_head = read_float(
        "StartDrawingHoldBodyOffsetFromHead",
        out.start_drawing_hold_body_offset_from_head,
    );
    out.stop_drawing_hold_body_offset_from_tail = read_float(
        "StopDrawingHoldBodyOffsetFromTail",
        out.stop_drawing_hold_body_offset_from_tail,
    );
    out.hold_let_go_gray_percent = read_float("HoldLetGoGrayPercent", out.hold_let_go_gray_percent);
    out.flip_head_and_tail_when_reverse = read_bool(
        "FlipHeadAndTailWhenReverse",
        out.flip_head_and_tail_when_reverse,
    );
    out.flip_hold_body_when_reverse =
        read_bool("FlipHoldBodyWhenReverse", out.flip_hold_body_when_reverse);
    out.top_hold_anchor_when_reverse =
        read_bool("TopHoldAnchorWhenReverse", out.top_hold_anchor_when_reverse);
    out.hold_active_is_add_layer = read_bool("HoldActiveIsAddLayer", out.hold_active_is_add_layer);
    let mut animations = NOTE_METRIC_KEYS.map(|_| crate::NotePartAnimation::default());
    for (animation, keys) in animations.iter_mut().zip(NOTE_METRIC_KEYS) {
        animation.length = read_float(keys.length, animation.length).abs().max(1e-6);
        animation.vivid = read_bool(keys.vivid, animation.vivid);
    }
    out.update_part_animations(|part, _| {
        let index = part as usize;
        let hold_count = NoteAnimPart::RollHead as usize - NoteAnimPart::HoldHead as usize;
        animations[if index < animations.len() {
            index
        } else {
            index - hold_count
        }]
    });
    for (part, keys) in NoteAnimPart::ALL.into_iter().zip(NOTE_METRIC_KEYS) {
        let default_translate = out.part_texture_translate(part);
        let addition_offset = [
            read_float(keys.add_x, default_translate.addition_offset[0]),
            read_float(keys.add_y, default_translate.addition_offset[1]),
        ];
        let note_color_spacing = [
            read_float(keys.spacing_x, default_translate.note_color_spacing[0]),
            read_float(keys.spacing_y, default_translate.note_color_spacing[1]),
        ];
        let note_color_count = read_int(keys.count, default_translate.note_color_count);
        let note_color_type = section
            .get(keys.color_type)
            .and_then(NoteColorType::from_metric)
            .unwrap_or(default_translate.note_color_type);
        out.set_part_texture_translate(
            part,
            NotePartTextureTranslate {
                addition_offset,
                note_color_spacing,
                note_color_count,
                note_color_type,
            },
        );
    }
    // ITGmania uses the corresponding Hold* metrics for roll graphics too.
    out.share_hold_texture_translate_with_rolls();
    out
}

pub fn animation_is_beat_based(data: &NoteskinData) -> bool {
    data.metrics
        .get("NoteDisplay", "AnimationIsBeatBased")
        .or_else(|| data.metrics.get("Global", "AnimationIsBeatBased"))
        .and_then(parse_ini_float)
        .is_some_and(|v| v > 0.5)
}

fn parse_ini_value(raw: &str) -> Option<&str> {
    let trimmed = raw.split_once("//").map_or(raw, |(prefix, _)| prefix);
    let trimmed = trimmed
        .split_once(';')
        .map_or(trimmed, |(prefix, _)| prefix);
    let value = trimmed.trim().trim_matches('"').trim_matches('\'');
    if value.is_empty() {
        return None;
    }
    Some(value)
}

fn parse_ini_int(raw: &str) -> Option<i32> {
    let value = parse_ini_value(raw)?;
    let bytes = value.as_bytes();
    let mut end = 0usize;
    if bytes.first().is_some_and(|b| *b == b'+' || *b == b'-') {
        end = 1;
    }
    let digit_start = end;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end == digit_start {
        return None;
    }
    let parsed = value[..end].parse::<i64>().ok()?;
    Some(parsed.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

#[must_use]
pub fn parse_ini_float(raw: &str) -> Option<f32> {
    let value = parse_ini_value(raw)?;
    value.parse::<f32>().ok()
}

fn resolve_skin_dir(root: &Path, game: &str, skin: &str) -> Option<PathBuf> {
    if skin.starts_with(['/', '\\']) || skin.contains(':') {
        return None;
    }
    // ITGmania appends fallback paths to the game directory, then common.
    // Resolve each component case insensitively, including Windows separators
    // on Unix, while keeping relative paths inside the noteskin root.
    let resolve = |base: &str| {
        let mut dir = root.join(base);
        let mut depth = 1usize;
        for component in skin.split(['/', '\\']) {
            match component {
                "" | "." => {}
                ".." => {
                    depth = depth.checked_sub(1)?;
                    dir.pop();
                }
                name => {
                    dir = find_child_dir_case_insensitive(&dir, name)?;
                    depth += 1;
                }
            }
        }
        dir.is_dir().then_some(dir)
    };
    resolve(game).or_else(|| resolve("common"))
}

fn cached_path_lookup(
    cache: &Mutex<PathLookupCache>,
    parent: &Path,
    name: &str,
) -> Option<Option<PathBuf>> {
    let parent = parent.to_string_lossy();
    cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&[parent.as_ref(), name] as &dyn KeyParts<2>)
        .cloned()
}

fn cache_path_lookup(
    cache: &Mutex<PathLookupCache>,
    parent: &Path,
    name: &str,
    value: Option<PathBuf>,
) {
    let parent = parent.to_string_lossy();
    cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(FoldedKey::new([parent.as_ref(), name]), value);
}

fn find_child_dir_case_insensitive(parent: &Path, name: &str) -> Option<PathBuf> {
    let cache = CHILD_DIR_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(cached) = cached_path_lookup(cache, parent, name) {
        return cached;
    }
    let Ok(entries) = fs::read_dir(parent) else {
        // A parent that cannot be listed has no such child. Like any other
        // miss, that holds until the lookups are cleared.
        cache_path_lookup(cache, parent, name, None);
        return None;
    };
    let mut found = None;
    for entry in entries.flatten() {
        let matches = entry
            .file_name()
            .to_str()
            .is_some_and(|entry_name| entry_name.eq_ignore_ascii_case(name));
        if !matches {
            continue;
        }
        // Directory enumeration already knows ordinary entry types. Follow
        // links (and retain the metadata fallback on errors) as before.
        let is_dir = match entry.file_type() {
            Ok(kind) if !kind.is_symlink() => kind.is_dir(),
            _ => entry.path().is_dir(),
        };
        if !is_dir {
            continue;
        }
        found = Some(entry.path());
        break;
    }
    cache_path_lookup(cache, parent, name, found.clone());
    found
}

fn find_file_with_prefix(dir: &Path, prefix: &str, png_only: bool) -> Option<PathBuf> {
    // GetPath's button/element and redirects may include asset subdirectories.
    // Match each directory case-insensitively before matching the file prefix.
    if let Some((parent, name)) = prefix.rsplit_once(['/', '\\']) {
        let mut dir = dir.to_path_buf();
        for component in parent.split(['/', '\\']) {
            match component {
                "" | "." => {}
                ".." => {
                    dir.pop();
                }
                name => dir = find_child_dir_case_insensitive(&dir, name)?,
            }
        }
        return find_file_with_prefix(&dir, name, png_only);
    }
    let caches =
        FILE_PREFIX_CACHE.get_or_init(|| std::array::from_fn(|_| Mutex::new(HashMap::new())));
    let cache = &caches[usize::from(png_only)];
    if let Some(cached) = cached_path_lookup(cache, dir, prefix) {
        return cached;
    }
    let entries = fs::read_dir(dir).ok()?;
    let mut match_count = 0usize;
    let mut chosen: Option<PathBuf> = None;
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if (png_only
            && !name
                .get(name.len().saturating_sub(4)..)
                .is_some_and(|ext| ext.eq_ignore_ascii_case(".png")))
            || !name
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        {
            continue;
        }
        let is_file = match entry.file_type() {
            Ok(kind) if !kind.is_symlink() => kind.is_file(),
            _ => entry.path().is_file(),
        };
        if !is_file {
            continue;
        }
        match_count += 1;
        let comes_first = chosen.as_ref().is_none_or(|current| {
            let current = current
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            name.bytes()
                .map(|byte| byte.to_ascii_lowercase())
                .lt(current.bytes().map(|byte| byte.to_ascii_lowercase()))
        });
        if comes_first {
            chosen = Some(entry.path());
        }
    }

    if let Some(chosen) = chosen.as_ref().filter(|_| !png_only && match_count > 1) {
        warn!(
            "multiple noteskin files matched prefix '{}' in '{}'; using '{}', ignoring {} others",
            prefix,
            dir.display(),
            chosen.display(),
            match_count - 1
        );
    }
    cache_path_lookup(cache, dir, prefix, chosen.clone());
    chosen
}

fn is_redir(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("redir"))
}

#[cfg(test)]
mod tests {
    use super::{
        IniData, ItgSkinRuntimeCache, NoteskinData, animation_is_beat_based, button_for_col,
        clear_data_cache, clear_lookup_caches, default_skin_candidates, default_skin_name,
        down_col, find_file_with_prefix, find_texture_with_prefix, load_itg_skin_from_roots,
        load_noteskin_data_cached, load_noteskin_data_cached_from_roots, normalized_game_name,
        normalized_skin_name, note_display_metrics, parse_ini_float, resolve_skin_dir,
        resolve_texture_expr, skin_name_is_default, song_lua_noteskin_exists_from_roots,
        song_lua_noteskin_metric_b_from_roots, song_lua_noteskin_metric_f_from_roots,
        song_lua_noteskin_metric_from_roots, song_lua_noteskin_names_from_roots,
        song_lua_noteskin_resolve_path_from_roots, texture_key_for_path,
    };
    use crate::{NoteAnimPart, NoteColorType, Style};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    pub(super) static LOOKUP_CACHE_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn temp_root(name: &str) -> PathBuf {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "deadsync-noteskin-itg-{name}-{}-{suffix}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn button_for_col_cycles_dance_panels() {
        assert_eq!(button_for_col(4, 0), "Left");
        assert_eq!(button_for_col(4, 1), "Down");
        assert_eq!(button_for_col(4, 2), "Up");
        assert_eq!(button_for_col(4, 3), "Right");
        assert_eq!(button_for_col(8, 4), "Left");
        assert_eq!(button_for_col(5, 0), "DownLeft");
        assert_eq!(button_for_col(5, 1), "UpLeft");
        assert_eq!(button_for_col(5, 2), "Center");
        assert_eq!(button_for_col(5, 3), "UpRight");
        assert_eq!(button_for_col(5, 4), "DownRight");
        assert_eq!(down_col(0), 0);
        assert_eq!(down_col(1), 0);
        assert_eq!(down_col(4), 1);
        assert_eq!(down_col(8), 1);
        assert_eq!(down_col(5), 2);
        assert_eq!(down_col(10), 2);
    }

    #[test]
    fn song_skins_keep_local_files_and_installed_fallbacks_separate() {
        let root = temp_root("song-local");
        let installed = root.join("noteskins");
        let common = installed.join("common/common");
        fs::create_dir_all(&common).unwrap();
        fs::write(
            common.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=common\n[NoteDisplay]\nTapMineAnimationLength=4\n",
        )
        .unwrap();
        fs::write(common.join("Fallback Tap Mine.png"), []).unwrap();
        for (song, length) in [("one", "2"), ("two", "3")] {
            let dir = root.join(song).join("SharedSkin");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("metrics.ini"), format!("[Global]\nFallbackNoteSkin=common\n[NoteDisplay]\nTapNoteAnimationLength={length}\n")).unwrap();
            fs::write(dir.join("Down Tap Note.png"), []).unwrap();
            let data = super::load_song_skin_data(
                &root.join(song),
                &[installed.clone()],
                "dance",
                "sharedskin",
            )
            .unwrap();
            assert_eq!(
                data.metrics.get("NoteDisplay", "TapNoteAnimationLength"),
                Some(length)
            );
            assert_eq!(
                data.metrics.get("NoteDisplay", "TapMineAnimationLength"),
                Some("4")
            );
            assert_eq!(
                data.resolve_path("Down", "Tap Note"),
                Some(dir.join("Down Tap Note.png"))
            );
            assert_eq!(
                data.resolve_path("Down", "Tap Mine"),
                Some(common.join("Fallback Tap Mine.png"))
            );
        }
        assert!(!installed.join("dance/SharedSkin").exists());
        for name in ["", "..", "../one/SharedSkin", "C:\\skin"] {
            assert!(
                super::load_song_skin_data(&root, &[installed.clone()], "dance", name).is_err()
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn normalized_names_trim_case_and_default_empty_skins() {
        assert_eq!(normalized_game_name(" Dance "), "dance");
        assert_eq!(normalized_skin_name(" Cel "), "cel");
        assert_eq!(normalized_skin_name(" \t "), "default");
        assert_eq!(default_skin_name(), "default");
        assert_eq!(default_skin_candidates(), ["default", "cel"]);
        assert!(skin_name_is_default(""));
        assert!(skin_name_is_default(" DEFAULT "));
        assert!(!skin_name_is_default("cel"));
    }

    #[test]
    fn borrowed_default_skin_check_matches_owned_ascii_normalization() {
        for (skin, expected) in [
            ("", true),
            (" \t ", true),
            ("default", true),
            (" DeFaUlT ", true),
            ("defaulted", false),
            ("cel", false),
            ("de_fault", false),
        ] {
            assert_eq!(skin_name_is_default(skin), expected, "skin={skin:?}");
            assert_eq!(
                skin_name_is_default(skin),
                normalized_skin_name(skin) == default_skin_name(),
                "skin={skin:?}"
            );
        }
    }

    #[test]
    fn borrowed_texture_expression_names_match_owned_quote_parsing() {
        for expression in [
            "'Fallback Explosion'",
            "  \"Down Tap Note\";  ",
            "'Tap Mine';,",
            "unquoted texture",
            "'mismatched\"",
            "''",
            "",
        ] {
            assert_eq!(
                super::parse_lua_quoted_ref(expression).map(str::to_owned),
                crate::lua::itg_parse_lua_quoted(expression),
                "expression={expression:?}"
            );
        }

        let expression = "  'Fallback Explosion'  ";
        let borrowed = super::parse_lua_quoted_ref(expression).expect("quoted expression");
        let source_start = expression.as_ptr() as usize;
        let source_end = source_start + expression.len();
        let borrowed_start = borrowed.as_ptr() as usize;
        assert_eq!(borrowed, "Fallback Explosion");
        assert!(borrowed_start >= source_start && borrowed_start < source_end);
    }

    #[test]
    fn inline_path_prefixes_preserve_exact_fallback_and_spill_text() {
        for (button, element, expected, borrowed) in [
            ("", "Tap Note", "Tap Note", true),
            ("Down", "", "Down", true),
            ("Down", "Tap Note", "Down Tap Note", false),
        ] {
            let prefix = super::itg_path_prefix(button, element);
            assert_eq!(prefix.as_str(), expected);
            assert_eq!(
                matches!(prefix, super::ItgPathPrefix::Borrowed(_)),
                borrowed
            );
            if !button.is_empty() {
                assert_eq!(
                    super::itg_fallback_path_prefix(element).as_str(),
                    format!("Fallback {element}")
                );
            }
        }

        let long_element = "x".repeat(super::INLINE_PATH_PREFIX_BYTES + 1);
        let prefix = super::itg_path_prefix("Down", &long_element);
        assert_eq!(prefix.as_str(), format!("Down {long_element}"));
        assert!(matches!(prefix, super::ItgPathPrefix::Inline(_)));
    }

    #[test]
    fn load_noteskin_data_uses_normalized_requested_name() {
        let _guard = LOOKUP_CACHE_TEST_LOCK.lock().unwrap();
        clear_lookup_caches();
        clear_data_cache();
        let root = temp_root("normalized-name");
        let skin_dir = root.join("dance/cel");
        let default_dir = root.join("dance/default");
        let common_dir = root.join("common/common");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::create_dir_all(&default_dir).unwrap();
        fs::create_dir_all(&common_dir).unwrap();

        let data = super::load_noteskin_data(&root, "dance", " CeL ").expect("noteskin data");

        assert_eq!(data.name, "cel");
        clear_data_cache();
    }

    #[test]
    fn clear_data_cache_reloads_noteskin_data() {
        let _guard = LOOKUP_CACHE_TEST_LOCK.lock().unwrap();
        clear_lookup_caches();
        clear_data_cache();
        let root = temp_root("data-cache");
        let skin_dir = root.join("dance/hot");
        fs::create_dir_all(&skin_dir).unwrap();
        let metrics = skin_dir.join("metrics.ini");
        fs::write(
            &metrics,
            "[Global]\nFallbackNoteSkin=hot\n[Down]\nFoo=old\n",
        )
        .unwrap();

        let loaded = load_noteskin_data_cached(&root, "dance", "hot").unwrap();
        assert_eq!(loaded.get_metric("Down", "Foo"), Some("old"));

        fs::write(
            &metrics,
            "[Global]\nFallbackNoteSkin=hot\n[Down]\nFoo=new\n",
        )
        .unwrap();
        let stale = load_noteskin_data_cached(&root, "dance", "hot").unwrap();
        assert_eq!(stale.get_metric("Down", "Foo"), Some("old"));

        clear_data_cache();
        let refreshed = load_noteskin_data_cached(&root, "dance", "hot").unwrap();
        assert_eq!(refreshed.get_metric("Down", "Foo"), Some("new"));

        let _ = fs::remove_dir_all(root);
        clear_lookup_caches();
        clear_data_cache();
    }

    #[test]
    fn data_cache_hits_borrow_normalized_lookup_keys() {
        let _guard = LOOKUP_CACHE_TEST_LOCK.lock().unwrap();
        clear_lookup_caches();
        clear_data_cache();
        let root = temp_root("borrowed-data-cache-key");
        let skin_dir = root.join("dance/hot");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=hot\n[Down]\nFoo=cached\n",
        )
        .unwrap();
        let first = load_noteskin_data_cached(&root, "dance", "hot").unwrap();
        fs::remove_dir_all(&root).unwrap();
        let upper_root = PathBuf::from(root.to_string_lossy().to_ascii_uppercase());

        let second = load_noteskin_data_cached(&upper_root, " DANCE ", " HOT ").unwrap();

        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(second.get_metric("down", "foo"), Some("cached"));
        clear_lookup_caches();
        clear_data_cache();
    }

    #[test]
    fn discover_skins_orders_preferred_and_filters_internal_dirs() {
        let root = temp_root("discover");
        fs::create_dir_all(root.join("dance/default")).unwrap();
        fs::create_dir_all(root.join("dance/cel")).unwrap();
        fs::create_dir_all(root.join("dance/Zeta")).unwrap();
        fs::create_dir_all(root.join("dance/alpha")).unwrap();
        fs::create_dir_all(root.join("dance/common")).unwrap();
        fs::create_dir_all(root.join("dance/.hidden")).unwrap();
        fs::create_dir_all(root.join("dance/empty")).unwrap();
        fs::write(root.join("dance/default/metrics.ini"), b"").unwrap();
        fs::write(root.join("dance/cel/NoteSkin.lua"), b"").unwrap();
        fs::write(root.join("dance/Zeta/NoteSkin.lua"), b"").unwrap();
        fs::write(root.join("dance/alpha/sprite.png"), b"").unwrap();
        fs::write(root.join("dance/common/metrics.ini"), b"").unwrap();
        fs::write(root.join("dance/.hidden/metrics.ini"), b"").unwrap();

        assert_eq!(
            super::discover_skins(&[root], " Dance "),
            ["default", "cel", "alpha", "zeta"]
        );
    }

    #[test]
    fn discover_skins_returns_default_list_when_none_found() {
        let root = temp_root("discover-empty");

        assert_eq!(super::discover_skins(&[root], "dance"), ["default", "cel"]);
    }

    #[test]
    fn load_noteskin_data_cached_from_roots_uses_first_loadable_root() {
        let _guard = LOOKUP_CACHE_TEST_LOCK.lock().unwrap();
        clear_lookup_caches();
        clear_data_cache();
        let missing_root = temp_root("data-roots-missing");
        let root = temp_root("data-roots");
        let skin_dir = root.join("dance/cel");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            b"[Global]\nFallbackNoteSkin=cel\n[Down]\nFoo=bar\n",
        )
        .unwrap();

        let loaded = load_noteskin_data_cached_from_roots(
            &[missing_root.clone(), root.clone()],
            "dance",
            "cel",
        )
        .expect("load from second root");

        assert_eq!(loaded.name, "cel");
        assert_eq!(loaded.get_metric("Down", "Foo"), Some("bar"));

        let _ = fs::remove_dir_all(missing_root);
        let _ = fs::remove_dir_all(root);
        clear_lookup_caches();
        clear_data_cache();
    }

    #[test]
    fn song_lua_noteskin_helpers_use_cached_root_data() {
        let _guard = LOOKUP_CACHE_TEST_LOCK.lock().unwrap();
        clear_lookup_caches();
        clear_data_cache();
        let root = temp_root("song-lua");
        let skin_dir = root.join("dance/lambda");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::write(skin_dir.join("Down Tap Note.png"), b"fake").unwrap();
        fs::write(
            skin_dir.join("metrics.ini"),
            b"[Global]\nFallbackNoteSkin=lambda\n[Down]\nFoo=bar\nZoom=1.25\nEnabled=1\nTap Note=Tap Note.png\n",
        )
        .unwrap();
        let roots = vec![root.clone()];

        assert!(song_lua_noteskin_exists_from_roots(
            &roots, "dance", "lambda"
        ));
        assert_eq!(
            song_lua_noteskin_names_from_roots(&roots, "dance"),
            ["lambda"]
        );
        assert_eq!(
            song_lua_noteskin_metric_from_roots(&roots, "dance", "lambda", "Down", "Foo"),
            Some("bar".to_string())
        );
        crate::perf::assert_no_churn(|| {
            assert_eq!(
                song_lua_noteskin_metric_f_from_roots(&roots, "dance", " LAMBDA ", "Down", "Zoom"),
                Some(1.25)
            );
            assert_eq!(
                song_lua_noteskin_metric_b_from_roots(
                    &roots, "dance", " LAMBDA ", "Down", "Enabled"
                ),
                Some(true)
            );
        });
        assert_eq!(
            song_lua_noteskin_resolve_path_from_roots(
                &roots, "dance", "lambda", "Down", "Tap Note"
            ),
            Some(skin_dir.join("Down Tap Note.png"))
        );

        let _ = fs::remove_dir_all(root);
        clear_lookup_caches();
        clear_data_cache();
    }

    #[test]
    fn load_itg_skin_from_roots_uses_default_fallback_candidates() {
        let missing_root = PathBuf::from("missing-root");
        let root = PathBuf::from("root");
        let mut calls = Vec::new();

        let loaded = load_itg_skin_from_roots(
            &[missing_root.clone(), root.clone()],
            "dance",
            "default",
            |root, game, skin| {
                calls.push((root.to_path_buf(), game.to_string(), skin.to_string()));
                if root == Path::new("root") && skin == "cel" {
                    Ok("loaded")
                } else {
                    Err("missing".to_string())
                }
            },
        )
        .expect("fallback skin should load");

        assert_eq!(loaded.value, "loaded");
        assert_eq!(loaded.skin, "cel");
        assert!(loaded.used_default_fallback);
        assert_eq!(
            calls,
            vec![
                (
                    missing_root.clone(),
                    "dance".to_string(),
                    "default".to_string()
                ),
                (root.clone(), "dance".to_string(), "default".to_string()),
                (missing_root, "dance".to_string(), "cel".to_string()),
                (root, "dance".to_string(), "cel".to_string()),
            ]
        );
    }

    #[test]
    fn itg_skin_runtime_cache_reuses_loaded_skin_by_style_and_name() {
        let cache = ItgSkinRuntimeCache::<String>::default();
        let style = Style {
            num_cols: 4,
            num_players: 1,
        };
        let mut loads = 0usize;
        assert!(cache.get(&style, "cel").is_none());

        let first = cache
            .get_or_load(&style, " CeL ", || {
                loads += 1;
                Ok("loaded".to_string())
            })
            .unwrap();
        let second = cache
            .get_or_load(&style, "cel", || {
                loads += 1;
                Ok("other".to_string())
            })
            .unwrap();

        assert_eq!(loads, 1);
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(first.as_str(), "loaded");
        assert!(Arc::ptr_eq(&first, &cache.get(&style, " CeL ").unwrap()));
        assert!(
            cache
                .get(
                    &Style {
                        num_cols: 5,
                        ..style
                    },
                    "cel"
                )
                .is_none()
        );

        drop(first);
        drop(second);
        assert!(cache.get(&style, "cel").is_none());
        let released = cache
            .get_or_load(&style, "cel", || {
                loads += 1;
                Ok("released".to_string())
            })
            .unwrap();
        assert_eq!(loads, 2);
        assert_eq!(released.as_str(), "released");

        cache.clear();
        let reloaded = cache
            .get_or_load(&style, "cel", || {
                loads += 1;
                Ok("reloaded".to_string())
            })
            .unwrap();
        assert_eq!(loads, 3);
        assert_eq!(reloaded.as_str(), "reloaded");
    }

    #[test]
    fn resolve_texture_expr_handles_getpath_quotes_and_arg0() {
        let _guard = LOOKUP_CACHE_TEST_LOCK.lock().unwrap();
        clear_lookup_caches();
        let root = temp_root("texture-expr");
        let skin_dir = root.join("dance/default");
        fs::create_dir_all(&skin_dir).unwrap();
        fs::write(skin_dir.join("Down Tap Note.png"), b"").unwrap();
        fs::write(skin_dir.join("Fallback Explosion.png"), b"").unwrap();
        let data = NoteskinData {
            overrides: Vec::new(),
            name: "default".to_string(),
            metrics: IniData::default(),
            search_dirs: vec![skin_dir.clone()],
        };
        let arg0 = skin_dir.join("Arg0.png");

        assert_eq!(
            resolve_texture_expr(&data, "NOTESKIN:GetPath('Down', 'Tap Note')", Some(&arg0),)
                .and_then(|path| path.file_name().map(std::borrow::ToOwned::to_owned)),
            Some("Down Tap Note.png".into())
        );
        assert_eq!(
            resolve_texture_expr(&data, "'Fallback Explosion'", Some(&arg0))
                .and_then(|path| path.file_name().map(std::borrow::ToOwned::to_owned)),
            Some("Fallback Explosion.png".into())
        );
        assert_eq!(
            resolve_texture_expr(&data, crate::actor::ITG_ARG0_TOKEN, Some(&arg0)),
            Some(arg0.clone())
        );
        clear_lookup_caches();
    }

    fn ini_section(section: &str, values: &[(&str, &str)]) -> IniData {
        let mut ini = IniData::default();
        for (key, value) in values {
            ini.set(section, key, value);
        }
        ini
    }

    #[test]
    fn note_display_metrics_parse_global_flags_and_offsets() {
        let metrics = ini_section(
            "NoteDisplay",
            &[
                ("DrawHoldHeadForTapsOnSameRow", "0"),
                ("FlipHoldBodyWhenReverse", "1"),
                ("HoldLetGoGrayPercent", "0.4"),
                ("TapNoteAnimationLength", "-2.5"),
                ("TapNoteAnimationIsVivid", "1"),
                ("TapNoteAdditionTextureCoordOffsetX", "0.125"),
                ("TapNoteAdditionTextureCoordOffsetY", "-0.25"),
                ("TapNoteNoteColorCount", "12"),
                ("TapNoteNoteColorType", "ProgressAlternate"),
            ],
        );

        let parsed = note_display_metrics(&metrics);
        let tap_anim = parsed.part_animation(NoteAnimPart::Tap);
        let tap_translate = parsed.part_texture_translate(NoteAnimPart::Tap);

        assert!(!parsed.draw_hold_head_for_taps_on_same_row);
        assert!(parsed.flip_hold_body_when_reverse);
        assert!((parsed.hold_let_go_gray_percent - 0.4).abs() <= f32::EPSILON);
        assert!((tap_anim.length - 2.5).abs() <= f32::EPSILON);
        assert!(tap_anim.vivid);
        assert_eq!(tap_translate.addition_offset, [0.125, -0.25]);
        assert_eq!(tap_translate.note_color_count, 12);
        assert_eq!(
            tap_translate.note_color_type,
            NoteColorType::ProgressAlternate
        );
    }

    #[test]
    fn note_display_metrics_keep_defaults_for_invalid_values() {
        let metrics = ini_section(
            "NoteDisplay",
            &[
                ("HoldHeadAnimationLength", "nope"),
                ("HoldHeadNoteColorCount", "nope"),
                ("HoldHeadNoteColorType", "unknown"),
            ],
        );

        let parsed = note_display_metrics(&metrics);
        let roll_anim = parsed.part_animation(NoteAnimPart::RollHead);
        let roll_translate = parsed.part_texture_translate(NoteAnimPart::RollHead);

        assert_eq!(roll_anim.length, 1.0);
        assert_eq!(roll_translate.note_color_count, 8);
        assert_eq!(roll_translate.note_color_type, NoteColorType::Denominator);
    }

    #[test]
    fn parse_ini_float_trims_quotes_and_comments() {
        assert_eq!(parse_ini_float(" \"1.25\" ; comment"), Some(1.25));
        assert_eq!(parse_ini_float(" -0.5 // comment"), Some(-0.5));
        assert_eq!(parse_ini_float(" nope "), None);
    }

    #[test]
    fn ini_metric_lookup_remains_ascii_case_insensitive() {
        let metrics = ini_section("NoteDisplay", &[("TapNoteAnimationLength", "2")]);
        assert_eq!(
            metrics.get("notedisplay", "tapnoteanimationlength"),
            Some("2")
        );
        assert_eq!(
            metrics.get("NOTEDISPLAY", "TAPNOTEANIMATIONLENGTH"),
            Some("2")
        );
    }

    #[test]
    fn ini_parser_preserves_global_and_repeated_section_values() {
        let metrics = IniData::parse(
            "GlobalKey = before\n[NoteDisplay]\nTapNoteAnimationLength = 2\n\
             [notedisplay]\nTapNoteAnimationIsVivid = 1\n",
        );

        assert_eq!(metrics.get("", "globalkey"), Some("before"));
        assert_eq!(
            metrics.get("NOTEDISPLAY", "tapnoteanimationlength"),
            Some("2")
        );
        assert_eq!(
            metrics.get("NoteDisplay", "TapNoteAnimationIsVivid"),
            Some("1")
        );
    }

    #[test]
    fn source_cache_keeps_case_insensitive_hits_after_small_catalog_limit() {
        let _guard = LOOKUP_CACHE_TEST_LOCK.lock().unwrap();
        clear_lookup_caches();
        clear_data_cache();
        let root = temp_root("many-skin-sources");
        let mut sources = Vec::new();
        for i in 0..super::LINEAR_SKIN_CACHE_LIMIT + 6 {
            let skin = format!("skin-{i:02}");
            let dir = root.join("dance").join(&skin);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("metrics.ini"),
                format!("[Global]\nFallbackNoteSkin={skin}\nNumber={i}\n"),
            )
            .unwrap();
            let data = load_noteskin_data_cached(&root, "dance", &skin).unwrap();
            sources.push((format!(" {} ", skin.to_ascii_uppercase()), data));
        }
        for (i, (alias, source)) in sources.iter().enumerate() {
            assert_eq!(
                source.metrics.get("global", "number"),
                Some(i.to_string().as_str())
            );
            crate::perf::assert_no_churn(|| {
                let cached = load_noteskin_data_cached(&root, " DANCE ", alias).unwrap();
                assert!(Arc::ptr_eq(source, &cached));
            });
        }
        let _ = fs::remove_dir_all(root);
        clear_lookup_caches();
        clear_data_cache();
    }

    #[test]
    fn animation_is_beat_based_reads_notedisplay_then_global() {
        let global = NoteskinData {
            overrides: Vec::new(),
            name: "global".to_string(),
            metrics: ini_section("Global", &[("AnimationIsBeatBased", "1")]),
            search_dirs: Vec::new(),
        };
        let override_off = NoteskinData {
            overrides: Vec::new(),
            name: "override".to_string(),
            metrics: {
                let mut metrics = ini_section("Global", &[("AnimationIsBeatBased", "1")]);
                metrics.merge_missing_from(&ini_section(
                    "NoteDisplay",
                    &[("AnimationIsBeatBased", "0")],
                ));
                metrics
            },
            search_dirs: Vec::new(),
        };

        assert!(animation_is_beat_based(&global));
        assert!(!animation_is_beat_based(&override_off));
    }

    #[test]
    fn relative_fallbacks_resolve_shared_skin_directories() {
        let root = temp_root("relative-fallback");
        let shared = root.join("common/Shared");
        let common = root.join("common/common");
        fs::create_dir_all(&shared).unwrap();
        fs::create_dir_all(&common).unwrap();
        fs::write(
            shared.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=common\n[NoteDisplay]\nLength=2\nSpacing=4\n",
        )
        .unwrap();
        fs::write(
            common.join("metrics.ini"),
            "[Global]\nFallbackNoteSkin=common\n[NoteDisplay]\nSpacing=8\n",
        )
        .unwrap();
        fs::write(shared.join("Down Tap Note.png"), []).unwrap();
        for (name, fallback) in [
            ("backslash", r"..\Common\Shared"),
            ("slash", "../COMMON/./SHARED"),
        ] {
            let entry = root.join("dance").join(name);
            fs::create_dir_all(&entry).unwrap();
            fs::write(
                entry.join("metrics.ini"),
                format!("[Global]\nFallbackNoteSkin={fallback}\n[NoteDisplay]\nLength=1\n"),
            )
            .unwrap();
            let data =
                super::load_noteskin_data(&root, "dance", name).expect("relative fallback loads");
            assert_eq!(data.search_dirs, [entry, shared.clone(), common.clone()]);
            assert_eq!(data.metrics.get("NoteDisplay", "Length"), Some("1"));
            assert_eq!(data.metrics.get("NoteDisplay", "Spacing"), Some("4"));
            assert_eq!(
                data.resolve_path("Down", "Tap Note"),
                Some(shared.join("Down Tap Note.png"))
            );
        }
        assert!(resolve_skin_dir(&root, "dance", "../../outside").is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn texture_paths_resolve_asset_subdirectories() {
        let root = temp_root("asset-subdirs");
        let skin = root.join("skin");
        let textures = skin.join("Arrow Tex/Nested");
        fs::create_dir_all(&textures).unwrap();
        let path = textures.join("_down tap fill 4x1.png");
        fs::write(&path, []).unwrap();
        fs::write(
            skin.join("Down Tap Note.redir"),
            "arrow tex/nested/_down tap fill",
        )
        .unwrap();
        let data = NoteskinData {
            name: "fixture".into(),
            metrics: IniData::default(),
            search_dirs: vec![skin],
            overrides: Vec::new(),
        };
        for button in ["ARROW TEX/NESTED/_down", r"arrow tex\nested\_down"] {
            assert_eq!(data.resolve_path(button, "tap fill"), Some(path.clone()));
        }
        assert_eq!(data.resolve_path("Down", "Tap Note"), Some(path.clone()));
        assert_eq!(
            find_texture_with_prefix(&data, "arrow tex/./nested/_DOWN TAP FILL"),
            Some(path)
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clear_lookup_caches_rechecks_missing_skin_dirs() {
        let _guard = LOOKUP_CACHE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_lookup_caches();
        let root = temp_root("skin-dir");
        fs::create_dir_all(root.join("dance")).unwrap();

        assert!(resolve_skin_dir(&root, "dance", "fresh").is_none());
        fs::create_dir_all(root.join("dance/Fresh")).unwrap();
        assert!(
            resolve_skin_dir(&root, "dance", "FRESH").is_none(),
            "missing directory result should remain cached until refresh"
        );

        clear_lookup_caches();
        assert_eq!(
            resolve_skin_dir(&root, "dance", "fresh"),
            Some(root.join("dance/Fresh"))
        );
        let _ = fs::remove_dir_all(&root);
        clear_lookup_caches();
    }

    #[test]
    fn clear_lookup_caches_rechecks_missing_parent_dirs() {
        let _guard = LOOKUP_CACHE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_lookup_caches();
        // Neither the game directory nor `common` exists under this root yet.
        let root = temp_root("skin-parent");

        assert!(resolve_skin_dir(&root, "dance", "fresh").is_none());
        fs::create_dir_all(root.join("dance/Fresh")).unwrap();
        assert!(
            resolve_skin_dir(&root, "dance", "FRESH").is_none(),
            "a missing parent directory should remain cached until refresh"
        );

        clear_lookup_caches();
        assert_eq!(
            resolve_skin_dir(&root, "dance", "fresh"),
            Some(root.join("dance/Fresh"))
        );
        let _ = fs::remove_dir_all(&root);
        clear_lookup_caches();
    }

    #[test]
    fn clear_lookup_caches_rechecks_missing_file_prefixes() {
        let _guard = LOOKUP_CACHE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_lookup_caches();
        let root = temp_root("file-prefix");
        let dir = root.join("dance/default");
        fs::create_dir_all(&dir).unwrap();

        assert!(find_file_with_prefix(&dir, "Tap Note", false).is_none());
        let path = dir.join("tap note alpha.PNG");
        fs::write(&path, []).unwrap();
        fs::write(dir.join("Tap Note Zulu.png"), []).unwrap();
        assert!(
            find_file_with_prefix(&dir, "TAP NOTE", false).is_none(),
            "missing file prefix result should remain cached until refresh"
        );

        clear_lookup_caches();
        assert_eq!(find_file_with_prefix(&dir, "TAP NOTE", false), Some(path));
        let _ = fs::remove_dir_all(&root);
        clear_lookup_caches();
    }

    #[test]
    fn lookup_cache_keeps_case_insensitive_filesystem_behavior() {
        let _guard = LOOKUP_CACHE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_lookup_caches();
        let root = temp_root("lookup-case");
        let dir = root.join("dance");
        let skin = dir.join("MiXeD");
        fs::create_dir_all(&skin).unwrap();
        let path = skin.join("TaP NoTe.png");
        fs::write(&path, []).unwrap();

        assert_eq!(
            super::find_child_dir_case_insensitive(&dir, "mixed"),
            Some(skin.clone())
        );
        assert_eq!(
            super::find_child_dir_case_insensitive(&dir, "MIXED"),
            Some(skin.clone())
        );
        assert_eq!(
            find_file_with_prefix(&skin, "tap note", false),
            Some(path.clone())
        );
        assert_eq!(find_file_with_prefix(&skin, "TAP NOTE", false), Some(path));

        let _ = fs::remove_dir_all(&root);
        clear_lookup_caches();
    }

    #[test]
    fn find_texture_with_prefix_uses_png_matches_in_search_order() {
        let _guard = LOOKUP_CACHE_TEST_LOCK.lock().unwrap();
        clear_lookup_caches();
        let root = temp_root("texture-prefix");
        let first = root.join("dance/default");
        let second = root.join("common/default");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        fs::write(first.join("_arrow.ini"), []).unwrap();
        fs::write(first.join("_arrow 0.lua"), []).unwrap();
        fs::write(first.join("_arrow z.png"), []).unwrap();
        fs::write(first.join("_arrow a.PNG"), []).unwrap();
        fs::write(second.join("_arrow first.png"), []).unwrap();
        let data = NoteskinData {
            overrides: Vec::new(),
            name: "test".to_string(),
            metrics: IniData::default(),
            search_dirs: vec![first.clone(), second.clone()],
        };

        assert_eq!(
            find_file_with_prefix(&first, "_arrow", false),
            Some(first.join("_arrow 0.lua"))
        );
        assert_eq!(
            find_texture_with_prefix(&data, "_ARROW"),
            Some(first.join("_arrow a.PNG"))
        );
        // A cached path belongs to the source directory, not to one variant.
        let mut variant = data.clone();
        variant
            .overrides
            .push((first.join("_arrow a.PNG"), second.join("_arrow first.png")));
        assert_eq!(
            find_texture_with_prefix(&variant, "_arrow"),
            Some(second.join("_arrow first.png"))
        );
        assert_eq!(
            find_texture_with_prefix(&data, "_arrow"),
            Some(first.join("_arrow a.PNG"))
        );

        assert!(find_texture_with_prefix(&data, "_missing").is_none());
        let added = first.join("_missing.png");
        fs::write(&added, []).unwrap();
        assert!(find_texture_with_prefix(&data, "_MISSING").is_none());
        clear_lookup_caches();
        assert_eq!(find_texture_with_prefix(&data, "_missing"), Some(added));
        let _ = fs::remove_dir_all(&root);
        clear_lookup_caches();
    }

    #[test]
    fn texture_key_for_path_prefers_asset_relative_path() {
        let path = Path::new("assets/noteskins/dance/default/Down Tap Note.png");
        let rel = Path::new("noteskins/dance/default/Down Tap Note.png");

        assert_eq!(
            texture_key_for_path(Some(rel), path, true),
            Some("noteskins/dance/default/Down Tap Note.png".to_string())
        );
    }

    #[test]
    fn texture_key_for_path_preserves_external_file_paths() {
        let path = std::env::current_dir()
            .unwrap()
            .join("external pack")
            .join("Tap Note.png");

        assert_eq!(
            texture_key_for_path(None, &path, true),
            Some(path.to_string_lossy().replace('\\', "/"))
        );
    }

    #[test]
    fn texture_key_for_path_rejects_missing_external_paths() {
        assert_eq!(
            texture_key_for_path(None, Path::new("missing.png"), false),
            None
        );
    }
}

#[cfg(test)]
#[path = "perf_tests.rs"]
mod perf_tests;
