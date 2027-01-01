use crate::bgchanges::bgchange_sets;
use crate::bgchanges::{
    bgchange_field_rejects_non_media, parse_bgchange_color, parse_bgchange_effect,
    parse_bgchange_rate, parse_bgchange_transition,
};
use crate::cache::{
    SerializableSongBackgroundLuaActivation, SerializableSongBackgroundLuaChange, SerializableSongForegroundChange,
    SerializableSongForegroundLuaChange,
};
use crate::folder::DirSnapshot;
use crate::media::{
    foreground_media_ext_rank, is_bgchange_movie_name, is_bgchange_movie_path,
    list_song_dir_rel_entries, path_uses_lua_like_itg, resolve_foreground_media_dir,
    resolve_song_path_like_itg, song_asset_entry_is_file, song_lua_entry_path_like_itg,
};
use crate::tags::{named_tag_values, parse_tag_val, starts_with_ci};
use deadlib_os::listing::{EntryKind, Listing};
use deadsync_chart::{SongBackgroundChange, SongBackgroundChangeTarget};
use rssp::parse::{bgchanges_values, decode_bytes, unescape_tag};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

fn strip_msd_comments(data: &[u8]) -> Cow<'_, [u8]> {
    // MsdFile::ReadBuf removes comments before parsing tag delimiters and
    // unescaping. An escaped slash is data, and the ending newline is retained.
    // Ordinary tags keep borrowing their input; only actual comments allocate.
    let mut clean: Option<Vec<u8>> = None;
    let mut start = 0;
    let mut index = 0;
    while let Some(offset) = deadlib_text::bytes::find2(b'/', b'\\', &data[index..]) {
        index += offset;
        if data[index] == b'\\' {
            index = (index + 2).min(data.len());
        } else if data.get(index + 1) == Some(&b'/') {
            clean
                .get_or_insert_with(|| Vec::with_capacity(data.len()))
                .extend_from_slice(&data[start..index]);
            index =
                deadlib_text::bytes::find(b'\n', &data[index..]).map_or(data.len(), |offset| index + offset);
            start = index;
        } else {
            index += 1;
        }
    }
    match clean {
        Some(mut clean) => {
            clean.extend_from_slice(&data[start..]);
            Cow::Owned(clean)
        }
        None => Cow::Borrowed(data),
    }
}

const MEDIA_CHANGE_TAGS: [&[u8]; 5] = [
    b"#BGCHANGES:",
    b"#BGCHANGES1:",
    b"#ANIMATIONS:",
    b"#BGCHANGES2:",
    b"#FGCHANGES:",
];

#[inline]
fn line_prefix_has_comment(line: &[u8]) -> bool {
    let mut index = 0;
    while let Some(offset) = deadlib_text::bytes::find2(b'/', b'\\', &line[index..]) {
        index += offset;
        if line[index] == b'\\' {
            index = (index + 2).min(line.len());
        } else if line.get(index + 1) == Some(&b'/') {
            return true;
        } else {
            index += 1;
        }
    }
    false
}

#[inline]
fn has_double_slash(bytes: &[u8]) -> bool {
    deadlib_text::bytes::find_short(bytes, b"//").is_some()
}

/// Scans `data` for `tags` without copying the file to strip MSD comments.
/// Returns `None` if a matching tag's value (or unterminated tail) contains
/// `//`, letting the caller fall back to `strip_msd_comments`.
fn scan_comment_aware_tags<'a>(data: &'a [u8], tags: &[&[u8]]) -> Option<Vec<(usize, &'a [u8])>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let Some(rel) = deadlib_text::bytes::find(b'#', &data[pos..]) else {
            break;
        };
        pos += rel;
        if pos > 0 && data[pos - 1] != b'\n' {
            let line_start =
                deadlib_text::bytes::rfind(b'\n', &data[..pos]).map_or(0, |nl| nl + 1);
            if line_prefix_has_comment(&data[line_start..pos]) {
                pos = deadlib_text::bytes::find(b'\n', &data[pos..])
                    .map_or(data.len(), |nl| pos + nl + 1);
                continue;
            }
        }
        let slice = &data[pos..];
        let Some(tag_index) = tags.iter().position(|tag| starts_with_ci(slice, tag)) else {
            pos += 1;
            continue;
        };
        let tag_len = tags[tag_index].len();
        if let Some((value, advance)) = parse_tag_val(slice, tag_len, true) {
            if has_double_slash(value) {
                return None;
            }
            out.push((tag_index, value));
            pos += advance;
        } else {
            if has_double_slash(&slice[tag_len..]) {
                return None;
            }
            pos += 1;
        }
    }
    Some(out)
}

#[inline]
fn raw_bgchange_value_has_content(raw: &[u8]) -> bool {
    let mut i = 0;
    while i < raw.len() {
        match raw.get(i..) {
            Some([b'\r', b'\n', ..]) => i += 2,
            Some([b'\n', ..]) => i += 1,
            _ => return true,
        }
    }
    false
}

#[derive(Default)]
struct MediaChangeValues<'a> {
    background: [Vec<&'a [u8]>; 2],
    foreground: Vec<&'a [u8]>,
}

impl<'a> MediaChangeValues<'a> {
    fn from_pairs(pairs: Vec<(usize, &'a [u8])>) -> Self {
        let mut values = Self::default();
        for (tag, value) in pairs {
            match tag {
                0..=2 => values.background[0].push(value),
                3 => values.background[1].push(value),
                _ => values.foreground.push(value),
            }
        }
        values
    }

    fn read(data: &'a [u8]) -> Self {
        let mut values = Self::default();
        let mut tags = named_tag_values(data, &MEDIA_CHANGE_TAGS);
        while let Some((tag, value)) = tags.next_with_tag() {
            match tag {
                0..=2 => values.background[0].push(value),
                3 => values.background[1].push(value),
                _ => values.foreground.push(value),
            }
        }
        values
    }

    fn has_any_content(&self) -> bool {
        self.background[0]
            .iter()
            .chain(&self.background[1])
            .chain(&self.foreground)
            .any(|raw| raw_bgchange_value_has_content(raw))
    }

    fn has_background_content(&self) -> bool {
        self.background[0]
            .iter()
            .chain(&self.background[1])
            .any(|raw| raw_bgchange_value_has_content(raw))
    }
}

pub(crate) struct SongChanges {
    pub background: [Vec<SongBackgroundChange>; 2],
    pub background_lua: BackgroundLuaChangeSet,
    pub foreground: ForegroundChangeSets,
}

pub(crate) fn resolve_song_changes_in(
    song_dir: &Path,
    dir_snapshot: Option<DirSnapshot<'_>>,
    simfile_data: &[u8],
    background_tag: &str,
    options: &crate::song::ParseSongOptions,
) -> SongChanges {
    let mut stripped_storage = None;
    let values = match scan_comment_aware_tags(simfile_data, &MEDIA_CHANGE_TAGS) {
        Some(pairs) => MediaChangeValues::from_pairs(pairs),
        None => {
            let clean: &[u8] = stripped_storage.insert(strip_msd_comments(simfile_data));
            MediaChangeValues::read(clean)
        }
    };
    let entries = if values.has_any_content() {
        match dir_snapshot {
            Some(snap) => snap.list_song_dir_rel_entries(),
            None => list_song_dir_rel_entries(song_dir),
        }
    } else {
        Vec::new()
    };
    let background_lua = background_lua_from_values(
        song_dir,
        dir_snapshot,
        background_tag,
        &entries,
        &values.background,
    );
    let foreground = foreground_from_values(song_dir, values.foreground, &entries, true, true);
    let background = std::array::from_fn(|layer| {
        resolve_background_changes_from_values(
            song_dir,
            dir_snapshot,
            values.background[layer].iter().copied(),
            &entries,
            &options.song_movie_roots,
            &options.random_movie_roots,
            &options.bg_animation_roots,
            layer == 1,
        )
    });
    SongChanges {
        background,
        background_lua,
        foreground,
    }
}

#[must_use]
pub fn simfile_uses_lua(song_dir: &Path, simfile_data: &[u8], background_tag: &str) -> bool {
    if resolve_song_path_like_itg(song_dir, background_tag)
        .is_some_and(|path| path_uses_lua_like_itg(&path))
    {
        return true;
    }
    let mut stripped_storage = None;
    let values = match scan_comment_aware_tags(simfile_data, &MEDIA_CHANGE_TAGS) {
        Some(pairs) => MediaChangeValues::from_pairs(pairs),
        None => {
            let clean: &[u8] = stripped_storage.insert(strip_msd_comments(simfile_data));
            MediaChangeValues::read(clean)
        }
    };
    if !values.has_any_content() {
        return false;
    }
    let entries = list_song_dir_rel_entries(song_dir);
    bgchange_values_use_lua(song_dir, values.background[0].iter().copied(), &entries)
        || bgchange_values_use_lua(song_dir, values.background[1].iter().copied(), &entries)
        || bgchange_values_use_lua(song_dir, values.foreground.iter().copied(), &entries)
}

#[must_use]
pub fn extract_foreground_changes(
    song_dir: &Path,
    simfile_data: &[u8],
) -> Vec<SerializableSongForegroundChange> {
    extract_foreground_change_sets_with(song_dir, simfile_data, true, false).media
}

pub struct ForegroundChangeSets {
    pub media: Vec<SerializableSongForegroundChange>,
    pub lua: Vec<SerializableSongForegroundLuaChange>,
    pub uses_lua: bool,
}

/// Resolves foreground media and Lua entries in one simfile and directory pass.
#[must_use]
pub fn extract_foreground_change_sets(
    song_dir: &Path,
    simfile_data: &[u8],
) -> ForegroundChangeSets {
    extract_foreground_change_sets_with(song_dir, simfile_data, true, true)
}

fn extract_foreground_change_sets_with(
    song_dir: &Path,
    simfile_data: &[u8],
    include_media: bool,
    include_lua: bool,
) -> ForegroundChangeSets {
    let mut stripped_storage = None;
    let raw_values: Vec<&[u8]> = match scan_comment_aware_tags(simfile_data, &[b"#FGCHANGES:"]) {
        Some(pairs) => pairs.into_iter().map(|(_, value)| value).collect(),
        None => {
            let clean: &[u8] = stripped_storage.insert(strip_msd_comments(simfile_data));
            named_tag_values(clean, &[b"#FGCHANGES:"]).collect()
        }
    };
    if !raw_values
        .iter()
        .any(|raw| raw_bgchange_value_has_content(raw))
    {
        return ForegroundChangeSets {
            media: Vec::new(),
            lua: Vec::new(),
            uses_lua: false,
        };
    }
    let entries = list_song_dir_rel_entries(song_dir);
    foreground_from_values(song_dir, raw_values, &entries, include_media, include_lua)
}

fn foreground_from_values<'a>(
    song_dir: &Path,
    values: impl IntoIterator<Item = &'a [u8]>,
    entries: &[String],
    include_media: bool,
    include_lua: bool,
) -> ForegroundChangeSets {
    let mut media = Vec::new();
    let mut lua = Vec::new();
    let mut uses_lua = false;
    for raw in values {
        let decoded = decode_bytes(raw);
        let text = unescape_tag(decoded.as_ref());
        for fields in bgchange_sets(text.as_ref(), entries) {
            let Some(target) = fields.get(1) else {
                continue;
            };
            let Some(path) = resolve_song_path_like_itg(song_dir, target) else {
                continue;
            };
            let path_uses_lua = path_uses_lua_like_itg(&path);
            uses_lua |= path_uses_lua;
            let Some(start_beat) = parse_start_beat(&fields) else {
                continue;
            };
            if include_lua && path_uses_lua {
                let path = song_lua_entry_path_like_itg(path);
                lua.push(SerializableSongForegroundLuaChange {
                    start_beat,
                    path: path.to_string_lossy().into_owned(),
                    name: target.to_string(),
                });
            } else if include_media && !path_uses_lua {
                let path = if path.is_dir() {
                    resolve_foreground_media_dir(&path)
                } else {
                    foreground_media_ext_rank(&path).is_some().then_some(path)
                };
                if let Some(path) = path {
                    media.push(SerializableSongForegroundChange {
                        start_beat,
                        path: path.to_string_lossy().into_owned(),
                    });
                }
            }
        }
    }
    sort_foreground_changes(
        &mut media,
        |change| change.start_beat,
    );
    sort_foreground_changes(&mut lua, |change| change.start_beat);
    ForegroundChangeSets {
        media,
        lua,
        uses_lua,
    }
}

#[must_use]
pub fn extract_foreground_lua_changes(
    song_dir: &Path,
    simfile_data: &[u8],
) -> Vec<SerializableSongForegroundLuaChange> {
    extract_foreground_change_sets_with(song_dir, simfile_data, false, true).lua
}

#[must_use]
pub fn extract_background_lua_changes(
    song_dir: &Path,
    simfile_data: &[u8],
    background_tag: &str,
) -> Vec<SerializableSongBackgroundLuaChange> {
    extract_background_lua_change_set(song_dir, simfile_data, background_tag).changes
}

pub struct BackgroundLuaChangeSet {
    pub changes: Vec<SerializableSongBackgroundLuaChange>,
    pub uses_lua: bool,
}

/// Resolves background Lua entries and detects Lua use in one directory pass.
#[must_use]
pub fn extract_background_lua_change_set(
    song_dir: &Path,
    simfile_data: &[u8],
    background_tag: &str,
) -> BackgroundLuaChangeSet {
    let mut stripped_storage = None;
    let values = match scan_comment_aware_tags(simfile_data, &MEDIA_CHANGE_TAGS) {
        Some(pairs) => MediaChangeValues::from_pairs(pairs),
        None => {
            let clean: &[u8] = stripped_storage.insert(strip_msd_comments(simfile_data));
            MediaChangeValues::read(clean)
        }
    };
    let entries = if values.has_background_content() {
        list_song_dir_rel_entries(song_dir)
    } else {
        Vec::new()
    };
    background_lua_from_values(song_dir, None, background_tag, &entries, &values.background)
}

fn background_lua_from_values(
    song_dir: &Path,
    dir_snapshot: Option<DirSnapshot<'_>>,
    background_tag: &str,
    entries: &[String],
    layers: &[Vec<&[u8]>; 2],
) -> BackgroundLuaChangeSet {
    let mut layer_1 = Vec::new();
    let mut uses_lua = false;
    let mut push_change = |start_beat: f32, path: PathBuf, is_dir: bool| {
        let resolved = song_lua_entry_path_like_itg(path.clone());
        let source = actor_entry_source(&path, resolved.as_path(), is_dir);
        let path = resolved;
        layer_1.push(([String::new(), "-songbackground-".to_owned(), String::new(), String::new(), String::new()], SerializableSongBackgroundLuaChange {
            start_beat,
            path: path.to_string_lossy().into_owned(),
            source: source.to_string_lossy().into_owned(),
            effect: String::new(),
            color1: None,
            layer: 0,
            activations: vec![SerializableSongBackgroundLuaActivation { start_beat, rate: 1.0, transition: String::new() }],
        }));
    };

    let background_lua = match dir_snapshot {
        Some(snap) => snap.resolve_background_lua_tag(background_tag),
        None => resolve_song_path_like_itg(song_dir, background_tag)
            .filter(|path| path_uses_lua_like_itg(path))
            .map(|path| {
                let is_dir = path.is_dir();
                (path, is_dir)
            }),
    };
    if let Some((path, is_dir)) = background_lua {
        uses_lua = true;
        push_change(0.0, path, is_dir);
    }

    uses_lua |= append_background_lua_changes(
        song_dir,
        layers[0].iter().copied(),
        entries,
        &mut layer_1,
    );
    let mut layer_1 = cache_background_lua_owners(layer_1, 0);

    let mut layer_2 = Vec::new();
    uses_lua |= append_background_lua_changes(
        song_dir,
        layers[1].iter().copied(),
        entries,
        &mut layer_2,
    );
    let layer_2 = cache_background_lua_owners(layer_2, 1);
    layer_1.extend(layer_2);
    BackgroundLuaChangeSet {
        changes: layer_1,
        uses_lua,
    }
}

fn append_background_lua_changes<'a>(
    song_dir: &Path,
    values: impl IntoIterator<Item = &'a [u8]>,
    entries: &[String],
    out: &mut Vec<([String; 5], SerializableSongBackgroundLuaChange)>,
) -> bool {
    let mut uses_lua = false;
    for raw in values {
        let decoded = decode_bytes(raw);
        let text = unescape_tag(decoded.as_ref());
        for fields in bgchange_sets(text.as_ref(), entries) {
            let Some(target) = fields.get(1) else {
                continue;
            };
            let Some(path) = resolve_song_path_like_itg(song_dir, target)
                .filter(|path| path_uses_lua_like_itg(path))
            else {
                continue;
            };
            uses_lua = true;
            let Some(start_beat) = parse_start_beat(&fields) else {
                continue;
            };
            let directory = path.is_dir();
            let path = song_lua_entry_path_like_itg(path);
            let source = actor_entry_source(&song_dir.join(target.as_ref()), &path, directory);
            let key = [
                parse_bgchange_effect(fields.get(4).map(AsRef::as_ref), fields.get(5).map(AsRef::as_ref), fields.get(6).map(AsRef::as_ref)),
                target.to_string(), fields.get(7).map_or_else(String::new, ToString::to_string),
                normalized_background_lua_color(fields.get(9).map(AsRef::as_ref)),
                normalized_background_lua_color(fields.get(10).map(AsRef::as_ref)),
            ];
            let effect = key[0].clone();
            let color1 = fields.get(9).and_then(|field| parse_background_lua_color(field));
            out.push((key, SerializableSongBackgroundLuaChange {
                start_beat,
                path: path.to_string_lossy().into_owned(),
                source: source.to_string_lossy().into_owned(),
                effect,
                color1,
                layer: 0,
                activations: vec![SerializableSongBackgroundLuaActivation {
                    start_beat, rate: parse_bgchange_rate(fields.get(2).map(AsRef::as_ref)),
                    transition: parse_bgchange_transition(fields.get(3).map(AsRef::as_ref), fields.get(8).map(AsRef::as_ref)),
                }],
            }));
        }
    }
    uses_lua
}

fn actor_entry_source(path: &Path, resolved: &Path, directory: bool) -> PathBuf {
    if directory {
        let filename = if resolved.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("xml")) {
            "default.xml"
        } else {
            "default.lua"
        };
        path.join(filename)
    } else {
        path.to_path_buf()
    }
}

fn parse_background_lua_color(field: &str) -> Option<[f32; 4]> {
    // Both separators are accepted directly. Keep legacy normalized input for
    // non-ASCII hex slice diagnostics.
    if field.is_ascii() {
        parse_bgchange_color(field)
    } else {
        parse_bgchange_color(&field.replace('^', ","))
    }
}

fn normalized_background_lua_color(field: Option<&str>) -> String {
    let Some(color) = field.and_then(parse_background_lua_color) else {
        return String::new();
    };
    let [r, g, b, a] =
        color.map(|component| (component * 255.0).round_ties_even().clamp(0.0, 255.0) as u8);
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut digits = [0; 8];
    for (pair, byte) in digits.as_chunks_mut::<2>().0.iter_mut().zip([r, g, b, a]) {
        pair[0] = HEX[usize::from(byte >> 4)];
        pair[1] = HEX[usize::from(byte & 15)];
    }
    let len = if a == 255 { 6 } else { 8 };
    let mut output = String::with_capacity(if a == 255 { 8 } else { 16 });
    output.push('#');
    output.push_str(std::str::from_utf8(&digits[..len]).expect("hex digits are ASCII"));
    output
}

fn cache_background_lua_owners(
    mut changes: Vec<([String; 5], SerializableSongBackgroundLuaChange)>, layer: u8,
) -> Vec<SerializableSongBackgroundLuaChange> {
    // Native BackgroundImpl caches the full BackgroundDef per layer. Beats,
    // rates and transitions belong to activations, never to the cache key.
    changes.sort_by(|a,b| a.1.start_beat.total_cmp(&b.1.start_beat));
    let mut owners: Vec<([String; 5], SerializableSongBackgroundLuaChange)> = Vec::new();
    for (key, mut change) in changes {
        if let Some((_, owner)) = owners.iter_mut().find(|(known, _)| *known == key) {
            owner.activations.append(&mut change.activations);
        } else {
            change.layer = layer;
            owners.push((key, change));
        }
    }
    owners.into_iter().map(|(_, owner)| owner).collect()
}

#[must_use]
pub fn resolve_background_changes_from_roots(
    song_dir: &Path,
    simfile_data: &[u8],
    song_movie_roots: &[PathBuf],
    random_movie_roots: &[PathBuf],
) -> Vec<SongBackgroundChange> {
    const LAYER1_TAGS: [&[u8]; 3] = [b"#BGCHANGES:", b"#BGCHANGES1:", b"#ANIMATIONS:"];
    let mut stripped_storage = None;
    let raw_values: Vec<&[u8]> = match scan_comment_aware_tags(simfile_data, &LAYER1_TAGS) {
        Some(pairs) => pairs.into_iter().map(|(_, value)| value).collect(),
        None => {
            let clean: &[u8] = stripped_storage.insert(strip_msd_comments(simfile_data));
            bgchanges_values(clean).collect()
        }
    };
    let entries = if raw_values
        .iter()
        .any(|raw| raw_bgchange_value_has_content(raw))
    {
        list_song_dir_rel_entries(song_dir)
    } else {
        Vec::new()
    };
    resolve_background_changes_from_values(
        song_dir,
        None,
        raw_values,
        &entries,
        song_movie_roots,
        random_movie_roots,
        &[],
        false,
    )
}

#[must_use]
pub fn resolve_background_layer2_changes_from_roots(
    song_dir: &Path,
    simfile_data: &[u8],
    song_movie_roots: &[PathBuf],
    random_movie_roots: &[PathBuf],
    bg_animation_roots: &[PathBuf],
) -> Vec<SongBackgroundChange> {
    let mut stripped_storage = None;
    let raw_values: Vec<&[u8]> = match scan_comment_aware_tags(simfile_data, &[b"#BGCHANGES2:"]) {
        Some(pairs) => pairs.into_iter().map(|(_, value)| value).collect(),
        None => {
            let clean: &[u8] = stripped_storage.insert(strip_msd_comments(simfile_data));
            named_tag_values(clean, &[b"#BGCHANGES2:"]).collect()
        }
    };
    if !raw_values
        .iter()
        .any(|raw| raw_bgchange_value_has_content(raw))
    {
        return Vec::new();
    }
    resolve_background_changes_from_values(
        song_dir,
        None,
        raw_values,
        &list_song_dir_rel_entries(song_dir),
        song_movie_roots,
        random_movie_roots,
        bg_animation_roots,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn resolve_background_changes_from_values<'a>(
    song_dir: &Path,
    dir_snapshot: Option<DirSnapshot<'_>>,
    values: impl IntoIterator<Item = &'a [u8]>,
    entries: &[String],
    song_movie_roots: &[PathBuf],
    random_movie_roots: &[PathBuf],
    bg_animation_roots: &[PathBuf],
    layer2: bool,
) -> Vec<SongBackgroundChange> {
    let mut out: Vec<SongBackgroundChange> = Vec::new();
    let mut beat_indices = None;
    let mut saw_no_song_bg = false;
    for raw in values {
        let decoded = decode_bytes(raw);
        let text = unescape_tag(decoded.as_ref());
        for fields in bgchange_sets(text.as_ref(), entries) {
            let Some(change) = parse_background_change_set(
                song_dir,
                &fields,
                song_movie_roots,
                random_movie_roots,
                bg_animation_roots,
                layer2,
            ) else {
                continue;
            };
            if matches!(change.target, SongBackgroundChangeTarget::NoSongBg) {
                saw_no_song_bg = true;
                continue;
            }
            upsert_background_change(&mut out, &mut beat_indices, change);
        }
    }

    if layer2 {
        out.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
        return out;
    }

    let BgchangeFallbackSummary {
        has_explicit_movie,
        beat_zero_still_ix,
        blocks_beat_zero,
        has_any_file,
    } = summarize_bgchange_fallbacks(&out);
    let needs_fallback_movie = !has_explicit_movie
        && if saw_no_song_bg {
            beat_zero_still_ix.is_some() || !blocks_beat_zero
        } else {
            !has_any_file && !blocks_beat_zero
        };
    if needs_fallback_movie
        && let Some(movie) = single_bgchange_song_movie(song_dir, dir_snapshot)
    {
        if saw_no_song_bg {
            if let Some(ix) = beat_zero_still_ix {
                out[ix].target = SongBackgroundChangeTarget::File(movie);
            } else {
                out.push(SongBackgroundChange::new(
                    0.0,
                    SongBackgroundChangeTarget::File(movie),
                ));
            }
        } else {
            out.push(SongBackgroundChange::new(
                0.0,
                SongBackgroundChangeTarget::File(movie),
            ));
        }
    }
    out.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BgchangeFallbackSummary {
    has_explicit_movie: bool,
    beat_zero_still_ix: Option<usize>,
    blocks_beat_zero: bool,
    has_any_file: bool,
}

fn summarize_bgchange_fallbacks(changes: &[SongBackgroundChange]) -> BgchangeFallbackSummary {
    let mut summary = BgchangeFallbackSummary {
        has_explicit_movie: false,
        beat_zero_still_ix: None,
        blocks_beat_zero: false,
        has_any_file: false,
    };
    for (index, change) in changes.iter().enumerate() {
        match &change.target {
            SongBackgroundChangeTarget::File(path) => {
                summary.has_any_file = true;
                if is_bgchange_movie_path(path) {
                    summary.has_explicit_movie = true;
                } else if change.start_beat <= 0.0 {
                    summary.beat_zero_still_ix = Some(index);
                }
            }
            _ if change.start_beat <= 0.0 => summary.blocks_beat_zero = true,
            _ => {}
        }
    }
    summary
}

fn parse_background_change_set(
    song_dir: &Path,
    fields: &[Cow<'_, str>],
    song_movie_roots: &[PathBuf],
    random_movie_roots: &[PathBuf],
    bg_animation_roots: &[PathBuf],
    allow_bg_animation: bool,
) -> Option<SongBackgroundChange> {
    let start_beat = fields.first()?.trim().parse::<f32>().unwrap_or(0.0);
    if bgchange_field_rejects_non_media(fields.get(1)?) {
        return None;
    }
    let target = resolve_bgchange_target_like_itg(
        song_dir,
        fields.get(1)?,
        song_movie_roots,
        random_movie_roots,
        bg_animation_roots,
        allow_bg_animation,
    )?;
    if fields
        .get(7)
        .is_some_and(|field| bgchange_field_rejects_non_media(field))
    {
        return None;
    }
    let mut change = SongBackgroundChange::new(start_beat, target);
    change.rate = parse_bgchange_rate(fields.get(2).map(AsRef::as_ref));
    change.transition = parse_bgchange_transition(
        fields.get(3).map(AsRef::as_ref),
        fields.get(8).map(AsRef::as_ref),
    );
    change.effect = parse_bgchange_effect(
        fields.get(4).map(AsRef::as_ref),
        fields.get(5).map(AsRef::as_ref),
        fields.get(6).map(AsRef::as_ref),
    );
    change.file2 = fields.get(7).and_then(|field| {
        resolve_bgchange_file_like_itg(song_dir, field, song_movie_roots, random_movie_roots)
    });
    change.color1 = fields.get(9).and_then(|field| parse_bgchange_color(field));
    change.color2 = fields.get(10).and_then(|field| parse_bgchange_color(field));
    Some(change)
}

fn resolve_bgchange_target_like_itg(
    song_dir: &Path,
    file1: &str,
    song_movie_roots: &[PathBuf],
    random_movie_roots: &[PathBuf],
    bg_animation_roots: &[PathBuf],
    allow_bg_animation: bool,
) -> Option<SongBackgroundChangeTarget> {
    let file1 = file1.trim();
    if file1.is_empty() {
        return None;
    }
    if file1.eq_ignore_ascii_case("-nosongbg-") {
        return Some(SongBackgroundChangeTarget::NoSongBg);
    }
    if file1.eq_ignore_ascii_case("-random-") {
        return Some(SongBackgroundChangeTarget::Random);
    }

    resolve_bgchange_file_like_itg(song_dir, file1, song_movie_roots, random_movie_roots)
        .map(SongBackgroundChangeTarget::File)
        .or_else(|| {
            (allow_bg_animation && bgchange_animation_exists(file1, bg_animation_roots))
                .then(|| SongBackgroundChangeTarget::Animation(file1.to_string()))
        })
}

fn resolve_bgchange_file_like_itg(
    song_dir: &Path,
    target: &str,
    song_movie_roots: &[PathBuf],
    random_movie_roots: &[PathBuf],
) -> Option<PathBuf> {
    let target = target.trim();
    if target.is_empty()
        || target.eq_ignore_ascii_case("-nosongbg-")
        || target.eq_ignore_ascii_case("-random-")
    {
        return None;
    }
    resolve_song_path_like_itg(song_dir, target)
        .filter(|path| path.is_file())
        .or_else(|| {
            resolve_global_bgchange_movie_like_itg(
                song_dir,
                target,
                song_movie_roots,
                random_movie_roots,
            )
        })
}

fn resolve_global_bgchange_movie_like_itg(
    song_dir: &Path,
    target: &str,
    song_movie_roots: &[PathBuf],
    random_movie_roots: &[PathBuf],
) -> Option<PathBuf> {
    if target.eq_ignore_ascii_case("-nosongbg-") {
        return None;
    }
    if let Some(group) = song_group_name(song_dir) {
        let grouped = format!("{group}/{target}");
        if let Some(path) = resolve_first_root_file(song_movie_roots, &grouped) {
            return Some(path);
        }
    }
    resolve_first_root_file(song_movie_roots, target)
        .or_else(|| resolve_first_root_file(random_movie_roots, target))
}

fn resolve_first_root_file(roots: &[PathBuf], target: &str) -> Option<PathBuf> {
    roots
        .iter()
        .find_map(|root| resolve_song_path_like_itg(root, target).filter(|path| path.is_file()))
}

fn bgchange_animation_exists(target: &str, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| {
        let Some(path) = resolve_song_path_like_itg(root, target) else {
            return false;
        };
        if path.is_file() {
            return true;
        }
        path.is_dir()
            && (resolve_song_path_like_itg(&path, "default.lua").is_some_and(|p| p.is_file())
                || resolve_song_path_like_itg(&path, "default.xml").is_some_and(|p| p.is_file()))
    })
}

fn song_group_name(song_dir: &Path) -> Option<String> {
    song_dir
        .parent()?
        .file_name()?
        .to_str()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn single_bgchange_song_movie(
    song_dir: &Path,
    dir_snapshot: Option<DirSnapshot<'_>>,
) -> Option<PathBuf> {
    let mut found: Option<PathBuf> = None;
    if let Some(snap) = dir_snapshot {
        for (name, kind) in snap.iter() {
            if name.starts_with("._") || !is_bgchange_movie_name(name) {
                continue;
            }
            let path = match kind {
                EntryKind::File => song_dir.join(name),
                EntryKind::Folder => continue,
                EntryKind::Other => {
                    let path = song_dir.join(name);
                    if !path.is_file() {
                        continue;
                    }
                    path
                }
            };
            if found.is_some() {
                return None;
            }
            found = Some(path);
        }
        return found;
    }

    if let Ok(mut listing) = Listing::open(song_dir) {
        let mut name = String::new();
        while let Some(entry) = listing.next_entry() {
            let Ok(entry) = entry else { continue };
            name.clear();
            let is_movie_file = if entry.push_name(&mut name) {
                !name.starts_with("._") && is_bgchange_movie_name(&name)
            } else {
                let os_name = entry.file_name();
                !os_name.as_encoded_bytes().starts_with(b"._")
                    && is_bgchange_movie_path(Path::new(&os_name))
            };
            if !is_movie_file {
                continue;
            }
            let path = match entry.kind() {
                EntryKind::File => {
                    if !name.is_empty() {
                        song_dir.join(&name)
                    } else {
                        song_dir.join(entry.file_name())
                    }
                }
                EntryKind::Folder => continue,
                EntryKind::Other => {
                    let path = if !name.is_empty() {
                        song_dir.join(&name)
                    } else {
                        song_dir.join(entry.file_name())
                    };
                    if !path.is_file() {
                        continue;
                    }
                    path
                }
            };
            if found.is_some() {
                return None;
            }
            found = Some(path);
        }
        return found;
    }

    let Ok(read_dir) = std::fs::read_dir(song_dir) else {
        return None;
    };
    for entry in read_dir.flatten() {
        let file_name = entry.file_name();
        if file_name.as_encoded_bytes().starts_with(b"._")
            || !is_bgchange_movie_path(Path::new(&file_name))
        {
            continue;
        }
        let path = entry.path();
        if !song_asset_entry_is_file(&entry, &path) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(path);
    }
    found
}

fn upsert_background_change(
    out: &mut Vec<SongBackgroundChange>,
    indices: &mut Option<deadlib_hash::FxHashMap<u32, usize>>,
    change: SongBackgroundChange,
) {
    // NaNs never replace an existing beat, including another NaN.
    if change.start_beat.is_nan() {
        out.push(change);
        return;
    }
    const INDEX_THRESHOLD: usize = 32;
    if out.len() < INDEX_THRESHOLD {
        if let Some(slot) = out
            .iter_mut()
            .find(|existing| existing.start_beat == change.start_beat)
        {
            *slot = change;
        } else {
            out.push(change);
        }
        return;
    }
    // Numeric equality merges both zero signs; all other non-NaN beats have
    // unique bit patterns. Store positions so replacements keep their first slot.
    let key = |beat: f32| if beat == 0.0 { 0 } else { beat.to_bits() };
    let indices = indices.get_or_insert_with(|| {
        let mut indices =
            deadlib_hash::FxHashMap::with_capacity_and_hasher(INDEX_THRESHOLD, Default::default());
        for (index, existing) in out.iter().enumerate() {
            if !existing.start_beat.is_nan() {
                indices.insert(key(existing.start_beat), index);
            }
        }
        indices
    });
    match indices.entry(key(change.start_beat)) {
        std::collections::hash_map::Entry::Occupied(slot) => out[*slot.get()] = change,
        std::collections::hash_map::Entry::Vacant(slot) => {
            slot.insert(out.len());
            out.push(change);
        }
    }
}

fn bgchange_target_uses_lua(song_dir: &Path, target: &str) -> bool {
    let target = target.trim();
    if target.is_empty()
        || target.eq_ignore_ascii_case("-nosongbg-")
        || target.eq_ignore_ascii_case("-random-")
    {
        return false;
    }
    resolve_song_path_like_itg(song_dir, target).is_some_and(|path| path_uses_lua_like_itg(&path))
}

fn bgchange_values_use_lua<'a>(
    song_dir: &Path,
    values: impl IntoIterator<Item = &'a [u8]>,
    entries: &[String],
) -> bool {
    values.into_iter().any(|raw| {
        let decoded = decode_bytes(raw);
        let text = unescape_tag(decoded.as_ref());
        bgchange_sets(text.as_ref(), entries).any(|fields| {
            fields
                .get(1)
                .is_some_and(|target| bgchange_target_uses_lua(song_dir, target))
        })
    })
}

fn parse_start_beat(fields: &[Cow<'_, str>]) -> Option<f32> {
    fields
        .first()
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite())
}

fn sort_foreground_changes<T>(
    out: &mut Vec<T>,
    start_beat: impl Fn(&T) -> f32,
) {
    // Song::AddForegroundChange inserts at upper_bound by beat. Equal beats
    // keep authored order, including duplicate paths and either signed zero.
    // parse_start_beat rejects nonfinite values before they enter this list.
    out.sort_by(|left, right| start_beat(left).partial_cmp(&start_beat(right))
        .expect("foreground beats are finite"));
}


#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_chart::SongBackgroundChangeTarget;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn media_pass_preserves_background_aliases_and_layer_order() {
        let source = br"
#ANIMATIONS:0=first.lua;
#BGCHANGES2:0=layer2.lua;
#bgchanges1:0=second.png;
#BGCHANGES:0=last.png;
#FGCHANGES:1=foreground.lua;
";
        let values = MediaChangeValues::read(source);
        assert_eq!(values.background[0], bgchanges_values(source).collect::<Vec<_>>());
        assert_eq!(values.background[1], [b"0=layer2.lua".as_slice()]);
        assert_eq!(values.foreground, [b"1=foreground.lua".as_slice()]);
    }

    #[test]
    fn msd_comments_keep_escapes_and_newlines() {
        for data in [b"plain".as_slice(), br"x\//y", br"\#FGCHANGES:0=lua;"] {
            assert!(matches!(strip_msd_comments(data), Cow::Borrowed(_)));
        }
        assert_eq!(
            strip_msd_comments(b"a// comment;=,\r\nb// last"),
            b"a\nb".as_slice()
        );
        assert_eq!(strip_msd_comments(br"x\//y// omit"), br"x\//y".as_slice());
        assert_eq!(strip_msd_comments(br"x\\// omit"), br"x\\".as_slice());
    }

    #[test]
    fn foreground_layers_survive_commented_changes() {
        let root = test_dir("fg-comment-layers");
        for name in ["input", "trivia", "lua"] {
            let path = root.join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("default.lua"), b"return Def.ActorFrame{}").unwrap();
        }
        let source = b"#FGCHANGES:0=input=1=0=0=1=====,\n\
            //0=trivia=1=0=0=1=====,// moved to Lua; #FGCHANGES:0=trivia;\n\
            0.010=lua=1=0=0=1=====,\n;";
        let sets = extract_foreground_change_sets(&root, source);
        assert!(sets.uses_lua);
        assert!(sets.media.is_empty());
        assert_eq!(sets.lua.len(), 2);
        assert_eq!(sets.lua[0].start_beat, 0.0);
        assert_eq!(sets.lua[1].start_beat, 0.01);
        for (change, name) in sets.lua.iter().zip(["input", "lua"]) {
            assert_eq!(
                PathBuf::from(&change.path),
                root.join(name).join("default.lua")
            );
        }
        let commented = b"// #FGCHANGES:0=lua=1=0=0=1;\n#TITLE:No Lua;";
        assert!(!simfile_uses_lua(&root, commented, ""));
        assert!(extract_foreground_lua_changes(&root, commented).is_empty());
    }

    #[test]
    fn bgchange_fallback_summary_preserves_last_still_and_flags() {
        let changes = vec![
            SongBackgroundChange::new(
                -4.0,
                SongBackgroundChangeTarget::File(PathBuf::from("first.png")),
            ),
            SongBackgroundChange::new(
                -2.0,
                SongBackgroundChangeTarget::Animation("blocked".to_string()),
            ),
            SongBackgroundChange::new(
                0.0,
                SongBackgroundChangeTarget::File(PathBuf::from("last.jpg")),
            ),
            SongBackgroundChange::new(4.0, SongBackgroundChangeTarget::Random),
            SongBackgroundChange::new(
                8.0,
                SongBackgroundChangeTarget::File(PathBuf::from("movie.mp4")),
            ),
        ];

        assert_eq!(
            summarize_bgchange_fallbacks(&changes),
            BgchangeFallbackSummary {
                has_explicit_movie: true,
                beat_zero_still_ix: Some(2),
                blocks_beat_zero: true,
                has_any_file: true,
            }
        );
    }

    #[test]
    fn simfile_uses_lua_detects_background_and_fgchanges() {
        let root = test_dir("uses-lua");
        let song_dir = root.join("Song");
        let fg_dir = song_dir.join("Visuals");
        fs::create_dir_all(&fg_dir).unwrap();
        fs::write(song_dir.join("modchart.lua"), b"lua").unwrap();
        fs::write(fg_dir.join("default.lua"), b"lua").unwrap();

        assert!(simfile_uses_lua(
            &song_dir,
            b"#TITLE:Lua Test;#BACKGROUND:modchart.lua;",
            "modchart.lua",
        ));
        assert!(simfile_uses_lua(
            &song_dir,
            b"#TITLE:Lua Test;#FGCHANGES:0=Visuals=1=0=0=0=0;",
            "",
        ));
    }

    #[test]
    fn detects_song_root_default_lua_from_dot_fgchange() {
        let root = test_dir("dot-fgchange");
        let song_dir = root.join("PLAY (Initiate Remix)");
        fs::create_dir_all(&song_dir).unwrap();
        let default_lua = song_dir.join("default.lua");
        fs::write(&default_lua, b"return Def.ActorFrame{}").unwrap();
        let simfile = b"#TITLE:PLAY;\
            #SUBTITLE:(Initiate Remix);\
            #FGCHANGES:-10.000=./=1.000=0=0=1;";

        let changes = extract_foreground_change_sets(&song_dir, simfile);

        assert!(changes.uses_lua);
        assert!(changes.media.is_empty());
        assert_eq!(changes.lua.len(), 1);
        assert_eq!(changes.lua[0].start_beat, -10.0);
        assert_eq!(PathBuf::from(&changes.lua[0].path), default_lua);
        assert!(simfile_uses_lua(&song_dir, simfile, ""));
    }

    #[test]
    fn foreground_equal_beats_preserve_authored_order_and_duplicate_instances() {
        let root = test_dir("foreground-order");
        fs::create_dir_all(&root).unwrap();
        for name in ["z.lua", "a.lua", "later.lua", "middle.lua"] {
            fs::write(root.join(name), "return Def.ActorFrame{}").unwrap();
        }
        let changes = extract_foreground_lua_changes(&root,
            b"#FGCHANGES:0=z.lua=1=0=0=0,-0=a.lua=1=0=0=0,0=z.lua=1=0=0=0,8=later.lua=1=0=0=0,4=middle.lua=1=0=0=0;");
        let names: Vec<_> = changes.iter().map(|change| change.name.as_str()).collect();
        assert_eq!(names, ["z.lua", "a.lua", "z.lua", "middle.lua", "later.lua"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn extracts_foreground_media_and_lua_changes() {
        let root = test_dir("fgchanges");
        let song_dir = root.join("Song");
        let media_dir = song_dir.join("animations");
        let lua_dir = song_dir.join("scripts");
        fs::create_dir_all(&media_dir).unwrap();
        fs::create_dir_all(&lua_dir).unwrap();
        let movie = media_dir.join("badapple.avi");
        let default_lua = lua_dir.join("Default.lua");
        fs::write(&movie, b"avi").unwrap();
        fs::write(&default_lua, b"lua").unwrap();

        let simfile = b"#FGCHANGES:4=animations=1=0=0=0=0,8=scripts=1=0=0=0=0;";
        let media = extract_foreground_changes(&song_dir, simfile);
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].start_beat, 4.0);
        assert_eq!(PathBuf::from(&media[0].path), movie);

        let lua = extract_foreground_lua_changes(&song_dir, simfile);
        assert_eq!(lua.len(), 1);
        assert_eq!(lua[0].start_beat, 8.0);
        assert_eq!(PathBuf::from(&lua[0].path), default_lua);
        assert_eq!(lua[0].name, "scripts");

        let alias = extract_foreground_lua_changes(
            &song_dir, b"#FGCHANGES:0=./scripts/Default.lua=1=0=0=0=0;",
        );
        assert_eq!(alias[0].name, "./scripts/Default.lua");
        assert_eq!(PathBuf::from(&alias[0].path), default_lua);

        let combined = extract_foreground_change_sets(&song_dir, simfile);
        assert_eq!(combined.media.len(), media.len());
        assert_eq!(combined.media[0].start_beat, media[0].start_beat);
        assert_eq!(combined.media[0].path, media[0].path);
        assert_eq!(combined.lua.len(), lua.len());
        assert_eq!(combined.lua[0].start_beat, lua[0].start_beat);
        assert_eq!(combined.lua[0].path, lua[0].path);
        assert_eq!(combined.lua[0].name, lua[0].name);
        assert_eq!(simfile_uses_lua(&song_dir, simfile, ""), combined.uses_lua);

        let media_only = b"#FGCHANGES:4=animations=1=0=0=0=0;";
        let combined = extract_foreground_change_sets(&song_dir, media_only);
        assert_eq!(combined.media.len(), 1);
        assert!(combined.lua.is_empty());
        assert!(!combined.uses_lua);
        assert!(!simfile_uses_lua(&song_dir, media_only, ""));

        let invalid_beat = b"#FGCHANGES:not-a-beat=scripts=1=0=0=0=0;";
        let combined = extract_foreground_change_sets(&song_dir, invalid_beat);
        assert!(combined.lua.is_empty());
        assert!(combined.uses_lua);
        assert!(simfile_uses_lua(&song_dir, invalid_beat, ""));

        let invalid_beat = b"#BGCHANGES:not-a-beat=scripts=1=0=0=0=0;";
        let background = extract_background_lua_change_set(&song_dir, invalid_beat, "");
        assert!(background.changes.is_empty());
        assert!(background.uses_lua);
        assert!(simfile_uses_lua(&song_dir, invalid_beat, ""));
    }

    #[test]
    fn exclude_lua_directories() {
        let song_dir = test_dir("background-directory");
        let background = song_dir.join("background");
        fs::create_dir_all(&background).unwrap();
        let script = background.join("default.lua");
        fs::write(&script, "return Def.ActorFrame{}").unwrap();
        let image = song_dir.join("scene.png");
        fs::write(&image, []).unwrap();
        let source = b"#BGCHANGES:0=background=1=0=0=1,4=scene.png=1=0=0=1;";
        let lua = extract_background_lua_changes(&song_dir, source, "");
        assert_eq!(lua.len(), 1);
        assert_eq!(PathBuf::from(&lua[0].path), script);
        let media = resolve_background_changes_from_roots(&song_dir, source, &[], &[]);
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].start_beat, 4.0);
        assert!(
            matches!(&media[0].target, SongBackgroundChangeTarget::File(path) if path == &image)
        );
    }

    #[test]
    fn background_sources_keep_directory_and_explicit_filename_spelling() {
        let root = test_dir("bg-source-spelling");
        let directory = root.join("bg");
        fs::create_dir_all(&directory).unwrap();
        let physical = directory.join("Default.lua");
        fs::write(&physical, b"return Def.Actor{}").unwrap();
        let changes = extract_background_lua_changes(&root, b"#BGCHANGES:0=bg=1,4=bg/Default.lua=1;", "");
        assert_eq!(changes.len(), 2);
        assert!(changes.iter().all(|c| PathBuf::from(&c.path) == physical));
        assert_eq!(PathBuf::from(&changes[0].source), directory.join("default.lua"));
        assert_eq!(PathBuf::from(&changes[1].source), physical);
        let encoded = bincode::encode_to_vec(&changes[0], bincode::config::standard()).unwrap();
        let (cached, _) = bincode::decode_from_slice::<SerializableSongBackgroundLuaChange, _>(&encoded, bincode::config::standard()).unwrap();
        assert_eq!(deadsync_chart::song::SongBackgroundLuaChange::from(cached).source, directory.join("default.lua"));
    }

    #[test]
    fn extracts_background_lua_changes() {
        let root = test_dir("bgchanges");
        let song_dir = root.join("Song");
        let bg_dir = song_dir.join("BG");
        let tagged_lua = song_dir.join("modchart.lua");
        fs::create_dir_all(&bg_dir).unwrap();
        let bg_default = bg_dir.join("default.lua");
        fs::write(&tagged_lua, b"lua").unwrap();
        fs::write(&bg_default, b"lua").unwrap();

        let changes = extract_background_lua_changes(
            &song_dir,
            b"#BGCHANGES:2=BG=1=0=0=0=0;",
            "modchart.lua",
        );

        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].start_beat, 0.0);
        assert_eq!(PathBuf::from(&changes[0].path), tagged_lua);
        assert_eq!(changes[1].start_beat, 2.0);
        assert_eq!(PathBuf::from(&changes[1].path), bg_default);
    }

    #[test]
    fn extracts_second_background_layer_after_first() {
        let root = test_dir("bgchanges2");
        let song_dir = root.join("Song");
        let layer_1 = song_dir.join("Layer1");
        let layer_2 = song_dir.join("Layer2");
        fs::create_dir_all(&layer_1).unwrap();
        fs::create_dir_all(&layer_2).unwrap();
        let layer_1_lua = layer_1.join("default.lua");
        let layer_2_lua = layer_2.join("default.lua");
        fs::write(&layer_1_lua, b"lua").unwrap();
        fs::write(&layer_2_lua, b"lua").unwrap();

        let simfile = b"#BGCHANGES:8=Layer1=1=0=0=0=0;\
            #BGCHANGES2:0=Layer2=1=0=0=1=UpperLeft===0.5^0.25^1^1;";
        let changes = extract_background_lua_changes(&song_dir, simfile, "");

        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].start_beat, 8.0);
        assert_eq!(PathBuf::from(&changes[0].path), layer_1_lua);
        assert_eq!(changes[1].start_beat, 0.0);
        assert_eq!(PathBuf::from(&changes[1].path), layer_2_lua);
        assert_eq!(changes[1].effect, "UpperLeft");
        assert_eq!(changes[1].color1, Some([0.5, 0.25, 1.0, 1.0]));
        let encoded = bincode::encode_to_vec(&changes[1], bincode::config::standard()).unwrap();
        let (cached, _) = bincode::decode_from_slice::<SerializableSongBackgroundLuaChange, _>(
            &encoded, bincode::config::standard()).unwrap();
        let owned = deadsync_chart::song::SongBackgroundLuaChange::from(cached);
        assert_eq!(owned.effect, "UpperLeft");
        assert_eq!(owned.color1, Some([0.5, 0.25, 1.0, 1.0]));
        assert!(simfile_uses_lua(&song_dir, simfile, ""));
    }

    #[test]
    fn resolves_root_random_movie_file() {
        let root = test_dir("bgchange-root-random-movie");
        let song_dir = root.join("songs").join("In The Groove").join("Anubis");
        let random_root = root.join("RandomMovies");
        fs::create_dir_all(&song_dir).unwrap();
        fs::create_dir_all(&random_root).unwrap();
        let movie = random_root.join("EV01439N.mpg");
        fs::write(&movie, b"mpg").unwrap();

        let changes = resolve_background_changes_from_roots(
            &song_dir,
            b"#BGCHANGES:8.000=EV01439N.mpg=1.000=0=0=1,;",
            &[],
            &[random_root],
        );

        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].start_beat, 8.0);
        assert!(matches!(
            &changes[0].target,
            SongBackgroundChangeTarget::File(path) if path == &movie
        ));
    }

    #[test]
    fn keeps_named_random_movie_after_random_marker() {
        let root = test_dir("bgchange-named-after-random");
        let song_dir = root.join("songs").join("In The Groove 2").join("Bloodrush");
        let random_root = root.join("RandomMovies");
        let random_group = random_root.join("In The Groove 2");
        fs::create_dir_all(&song_dir).unwrap();
        fs::create_dir_all(&random_group).unwrap();
        let still = song_dir.join("Bloodrush-bg.png");
        let first_movie = random_group.join("628_JumpBack.mpg");
        let later_movie = random_group.join("963_JumpBack.mpg");
        fs::write(&still, b"png").unwrap();
        fs::write(&first_movie, b"mpg").unwrap();
        fs::write(&later_movie, b"mpg").unwrap();

        let changes = resolve_background_changes_from_roots(
            &song_dir,
            b"#BGCHANGES:0.000=Bloodrush-bg.png=1.000=0=0=1=====,\
              12.000=In The Groove 2/628_JumpBack.mpg=0.000=0=0=1===FadeRight==,\
              29.000=-random-=1.000=0=0=1=====,\
              61.000=In The Groove 2/963_JumpBack.mpg=1.000=0=0=1=====,;",
            &[],
            &[random_root],
        );

        assert_eq!(changes.len(), 4);
        assert_eq!(
            changes
                .iter()
                .map(|change| change.start_beat)
                .collect::<Vec<_>>(),
            vec![0.0, 12.0, 29.0, 61.0]
        );
        assert!(matches!(
            &changes[1].target,
            SongBackgroundChangeTarget::File(path) if path == &first_movie
        ));
        assert!(matches!(
            &changes[2].target,
            SongBackgroundChangeTarget::Random
        ));
        assert!(matches!(
            &changes[3].target,
            SongBackgroundChangeTarget::File(path) if path == &later_movie
        ));
        assert_eq!(changes[1].rate, 0.0);
        assert_eq!(changes[1].transition, "FadeRight");
        assert_eq!(changes[2].rate, 1.0);
        assert!(changes[2].transition.is_empty());
    }

    #[test]
    fn parses_effect_and_color_fields() {
        let root = test_dir("bgchange-effect-color");
        let song_dir = root
            .join("songs")
            .join("In The Groove 2")
            .join("Agent Blatant");
        let random_root = root.join("RandomMovies");
        let random_group = random_root.join("In The Groove 2");
        fs::create_dir_all(&song_dir).unwrap();
        fs::create_dir_all(&random_group).unwrap();
        let movie = random_group.join("429_JumpBack.mpg");
        fs::write(&movie, b"mpg").unwrap();

        let changes = resolve_background_changes_from_roots(
            &song_dir,
            b"#BGCHANGES:120.000=In The Groove 2/429_JumpBack.mpg=1.000=0=0=1=SongBgWithMovieViz====0.5^0.5^0.5^1,;",
            &[],
            &[random_root],
        );

        assert_eq!(changes.len(), 1);
        assert!(matches!(
            &changes[0].target,
            SongBackgroundChangeTarget::File(path) if path == &movie
        ));
        assert_eq!(changes[0].effect, "SongBgWithMovieViz");
        assert_eq!(changes[0].color2, Some([0.5, 0.5, 0.5, 1.0]));
    }

    #[test]
    fn resolves_layer2_global_flash_animation() {
        let root = test_dir("bgchange-layer2-flash");
        let song_dir = root.join("songs").join("Pack").join("Song");
        let bg_anim_root = root.join("BGAnimations");
        let white_flash = bg_anim_root.join("white flash");
        fs::create_dir_all(&song_dir).unwrap();
        fs::create_dir_all(&white_flash).unwrap();
        fs::write(white_flash.join("default.lua"), "return Def.Quad{}").unwrap();

        let changes = resolve_background_layer2_changes_from_roots(
            &song_dir,
            b"#BGCHANGES2:32.000=white flash=1.000=0=0=1=====,;",
            &[],
            &[],
            &[bg_anim_root],
        );

        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].start_beat, 32.0);
        assert!(matches!(
            &changes[0].target,
            SongBackgroundChangeTarget::Animation(name) if name == "white flash"
        ));
    }

    #[test]
    fn comment_aware_tag_scan_matches_strip_msd_comments() {
        let cases: &[&[u8]] = &[
            b"#TITLE:Plain;\n#BGCHANGES:;\n#NOTES:\n// measure 0\n1000\n,\n// measure 1\n0100\n;",
            b"// #BGCHANGES:0=ignored.png=1;\n#BGCHANGES:4=real.png=1;\n// tail",
            b"#TITLE:a\\/\\/b;#BGCHANGES:0=ok.png=1; // #FGCHANGES:0=nope.lua=1;\n#FGCHANGES:2=yes.lua=1;",
            b"#BGCHANGES:0=a.png=1 // ; commented semi\n,4=b.png=1;",
            b"#BGCHANGES:0=a.png=1\n// comment between\n#FGCHANGES:1=f.lua=1;",
            b"#TITLE:backslash_eol\\\n// #BGCHANGES:0=ignored2.png=1;\n#BGCHANGES2:8=l2.png=1;",
            b"#BGCHANGES:0=sub/dir/pic.png=1;",
            b"#ANIMATIONS:0=anim.png=1;#BGCHANGES1:4=bg1.png=1;",
        ];
        for &case in cases {
            let expected: Vec<(usize, Vec<u8>)> = {
                let clean = strip_msd_comments(case);
                let mut tags = named_tag_values(clean.as_ref(), &MEDIA_CHANGE_TAGS);
                let mut out = Vec::new();
                while let Some((idx, val)) = tags.next_with_tag() {
                    out.push((idx, val.to_vec()));
                }
                out
            };
            let actual: Vec<(usize, Vec<u8>)> = match scan_comment_aware_tags(case, &MEDIA_CHANGE_TAGS) {
                Some(pairs) => pairs.into_iter().map(|(i, v)| (i, v.to_vec())).collect(),
                None => {
                    let clean = strip_msd_comments(case);
                    let mut tags = named_tag_values(clean.as_ref(), &MEDIA_CHANGE_TAGS);
                    let mut out = Vec::new();
                    while let Some((idx, val)) = tags.next_with_tag() {
                        out.push((idx, val.to_vec()));
                    }
                    out
                }
            };
            assert_eq!(actual, expected, "mismatch for {:?}", String::from_utf8_lossy(case));
        }
        // Confirm plain simfile with measure comments takes the zero-copy fast path.
        assert!(scan_comment_aware_tags(cases[0], &MEDIA_CHANGE_TAGS).is_some());
        assert!(scan_comment_aware_tags(cases[1], &MEDIA_CHANGE_TAGS).is_some());
        assert!(scan_comment_aware_tags(cases[2], &MEDIA_CHANGE_TAGS).is_some());
        assert!(scan_comment_aware_tags(cases[6], &MEDIA_CHANGE_TAGS).is_some());
    }

    fn test_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "deadsync-simfile-changes-{name}-{}-{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
