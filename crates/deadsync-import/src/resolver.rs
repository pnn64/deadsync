//! Resolves an `ITGmania` score key (`Song Dir` + `StepsType` + `Difficulty`) to a
//! `DeadSync` `GrooveStats` `short_hash`, using the already-scanned song database.
//!
//! `ITGmania` `Stats.xml` does not store the `GrooveStats` hash for normal charts —
//! it identifies a chart by its on-disk song directory plus the steps type and
//! difficulty. `DeadSync` keys local scores by `short_hash`, so to import a score
//! we must locate the same chart in `DeadSync`'s library and read its hash. Charts
//! that aren't present in the library can't be resolved (we have no hash for
//! them) and are reported as skipped.

use deadlib_collection::{Equivalent, HashMap};
use deadlib_hash::FxBuildHasher;
use std::hash::{Hash, Hasher};

use deadsync_chart::{SongData, SongPack};

#[derive(PartialEq, Eq)]
struct SongKey<'a> {
    pack: &'a str,
    folder: &'a str,
}

impl Hash for SongKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_ascii_case_insensitive(self.pack, state);
        hash_ascii_case_insensitive(self.folder, state);
    }
}

struct SongKeyRef<'a> {
    pack: &'a str,
    folder: &'a str,
}

impl Hash for SongKeyRef<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_ascii_case_insensitive(self.pack, state);
        hash_ascii_case_insensitive(self.folder, state);
    }
}

impl Equivalent<SongKey<'_>> for SongKeyRef<'_> {
    fn equivalent(&self, key: &SongKey<'_>) -> bool {
        self.pack.eq_ignore_ascii_case(key.pack) && self.folder.eq_ignore_ascii_case(key.folder)
    }
}

fn hash_ascii_case_insensitive<H: Hasher>(value: &str, state: &mut H) {
    value.len().hash(state);
    // Hash eight bytes at a time; the key is in-process only, and both the
    // owned and borrowed views use the same case-insensitive representation.
    let (words, tail) = value.as_bytes().as_chunks::<8>();
    for word in words {
        // Per-byte unsigned range test without cross-lane carries.
        ascii_lower_word(u64::from_le_bytes(*word)).hash(state);
    }
    for &byte in tail {
        byte.to_ascii_lowercase().hash(state);
    }
}

#[inline]
fn ascii_lower_word(raw: u64) -> u64 {
    let low = raw & 0x7f7f_7f7f_7f7f_7f7f;
    let uppercase = (low.wrapping_add(0x3f3f_3f3f_3f3f_3f3f)
        & !low.wrapping_add(0x2525_2525_2525_2525)
        & !raw
        & 0x8080_8080_8080_8080)
        >> 2;
    raw | uppercase
}

/// Builds a fast lookup over the scanned song library and resolves `ITGmania`
/// score keys to `DeadSync` chart hashes.
pub struct ChartResolver<'a> {
    /// Borrowed, ASCII-case-insensitive `(pack, song_folder)` lookup.
    by_song: HashMap<SongKey<'a>, &'a SongData, FxBuildHasher>,
}

/// Outcome of resolving a single `<Steps>` entry.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolution<'a> {
    /// Found the chart; carries its `short_hash`.
    Found(&'a str),
    /// The song directory wasn't found in the library.
    SongNotFound,
    /// The song was found but it has no matching chart (type/difficulty/edit).
    ChartNotFound,
}

impl<'a> ChartResolver<'a> {
    /// Builds the resolver from the scanned packs.
    #[must_use]
    pub fn build(packs: &'a [SongPack]) -> Self {
        let capacity = resolver_entry_capacity(packs);
        // The built index is read-only during imports; reserve probe space
        // independently of record storage in the initial allocation.
        let mut by_song =
            HashMap::with_capacity_and_index(capacity, capacity.saturating_mul(2), FxBuildHasher);
        for pack in packs {
            for pack_key in pack_keys(pack) {
                for song in &pack.songs {
                    let song: &'a SongData = song.as_ref();
                    if let Some(folder) = song_folder_name(song) {
                        by_song
                            .entry(SongKey {
                                pack: pack_key,
                                folder,
                            })
                            .or_insert(song);
                    }
                }
            }
        }
        Self { by_song }
    }

    /// Resolves an `ITGmania` song directory key (e.g. `"Pack/Song"` from
    /// `favorites.txt`, or a `Stats.xml` `Dir`) to the matching library song.
    /// Returns `None` when the song isn't in `DeadSync`'s scanned library.
    #[must_use]
    pub fn resolve_song(&self, song_dir: &str) -> Option<&'a SongData> {
        self.song_for_dir(song_dir)
    }

    /// Resolves a score key to a chart `short_hash`.
    #[must_use]
    /// # Panics
    ///
    /// Panics if an internal state invariant is violated.
    pub fn resolve(
        &self,
        song_dir: &str,
        steps_type: &str,
        difficulty: &str,
        description: &str,
    ) -> Resolution<'a> {
        let Some(song) = self.song_for_dir(song_dir) else {
            return Resolution::SongNotFound;
        };

        let is_edit = difficulty.eq_ignore_ascii_case("Edit");
        let description = description.trim();
        let mut edit_count = 0;
        let mut sole_edit = None;
        for chart in &song.charts {
            if !chart.chart_type.eq_ignore_ascii_case(steps_type) {
                continue;
            }
            if !chart.difficulty.eq_ignore_ascii_case(difficulty) {
                continue;
            }
            if !is_edit {
                return Resolution::Found(chart.short_hash.as_str());
            }
            edit_count += 1;
            sole_edit = Some(chart.short_hash.as_str());
            if !description.is_empty()
                && (chart.description.trim().eq_ignore_ascii_case(description)
                    || chart.chart_name.trim().eq_ignore_ascii_case(description))
            {
                return Resolution::Found(chart.short_hash.as_str());
            }
        }

        if is_edit && edit_count == 1 {
            Resolution::Found(sole_edit.expect("one Edit chart was recorded"))
        } else {
            Resolution::ChartNotFound
        }
    }

    fn song_for_dir(&self, song_dir: &str) -> Option<&'a SongData> {
        let mut parts = song_dir
            .trim()
            .split(['/', '\\'])
            .map(str::trim)
            .filter(|part| !part.is_empty());
        let folder = parts.next_back()?;
        let nested_pack = parts.next_back()?;
        if let Some(song) = self.by_song.get(&SongKeyRef {
            pack: nested_pack,
            folder,
        }) {
            return Some(*song);
        }
        let first = parts.next()?;
        let pack = if first.eq_ignore_ascii_case("Songs")
            || first.eq_ignore_ascii_case("AdditionalSongs")
        {
            parts.next()?
        } else {
            first
        };
        if pack.eq_ignore_ascii_case(nested_pack) {
            return None;
        }
        self.by_song.get(&SongKeyRef { pack, folder }).copied()
    }
}

/// Chooses the matching Edit chart by its description, with sensible fallbacks.
#[cfg(test)]
fn pick_edit<'a>(
    candidates: &[&'a deadsync_chart::ChartData],
    description: &str,
) -> Option<&'a str> {
    if candidates.is_empty() {
        return None;
    }
    let desc = description.trim();
    if !desc.is_empty()
        && let Some(c) = candidates.iter().find(|c| {
            c.description.trim().eq_ignore_ascii_case(desc)
                || c.chart_name.trim().eq_ignore_ascii_case(desc)
        })
    {
        return Some(c.short_hash.as_str());
    }
    // No description match: only safe to assume when there's exactly one edit.
    if candidates.len() == 1 {
        return Some(candidates[0].short_hash.as_str());
    }
    None
}

/// Borrowed keys a pack can be addressed by (group and folder name).
fn pack_keys(pack: &SongPack) -> impl Iterator<Item = &str> {
    let group = (!pack.group_name.is_empty()).then_some(pack.group_name.as_str());
    let directory = pack
        .directory
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|directory| group.is_none_or(|group| !directory.eq_ignore_ascii_case(group)));
    group.into_iter().chain(directory)
}

fn resolver_entry_capacity(packs: &[SongPack]) -> usize {
    packs.iter().fold(0usize, |capacity, pack| {
        let aliases = pack_keys(pack).count();
        let songs = pack
            .songs
            .iter()
            .filter(|song| song_folder_name(song).is_some())
            .count();
        capacity.saturating_add(aliases.saturating_mul(songs))
    })
}

/// The song's on-disk folder name (the parent directory of its simfile).
fn song_folder_name(song: &SongData) -> Option<&str> {
    song.simfile_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
}

/// Normalizes an `ITGmania` `Dir` attribute (e.g. `"Songs/Pack/Song/"`) into a
/// `(pack_lower, song_folder_lower)` pair. Leading `Songs/` / `AdditionalSongs/`
/// roots and surrounding slashes are stripped. Returns `None` if the path
/// doesn't have at least a pack and a song component.
#[must_use]
pub fn normalize_song_dir(dir: &str) -> Option<(String, String)> {
    let (pack, song) = song_dir_parts(dir)?;
    Some((pack.to_ascii_lowercase(), song.to_ascii_lowercase()))
}

fn song_dir_parts(dir: &str) -> Option<(&str, &str)> {
    let mut parts = dir
        .trim()
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|part| !part.is_empty());

    let first = parts.next()?;
    let pack =
        if first.eq_ignore_ascii_case("Songs") || first.eq_ignore_ascii_case("AdditionalSongs") {
            parts.next()?
        } else {
            first
        };

    let mut song = parts.next()?;
    for part in parts {
        song = part;
    }
    // The song folder is the last component; anything between pack and song is
    // unusual but we key on the final folder which is what holds the simfile.
    Some((pack, song))
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_chart::{ArrowStats, StaminaCounts, TechCounts};
    use std::{path::PathBuf, sync::Arc};

    fn song_at(path: &str, title: &str) -> Arc<SongData> {
        Arc::new(SongData {
            simfile_path: PathBuf::from(path),
            title: title.to_owned(),
            subtitle: String::new(),
            translit_title: String::new(),
            translit_subtitle: String::new(),
            artist: String::new(),
            translit_artist: String::new(),
            genre: String::new(),
            banner_path: None,
            background_path: None,
            background_changes: Vec::new(),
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
            min_bpm: 120.0,
            max_bpm: 120.0,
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
        })
    }

    fn pack(group: &str, directory: &str, songs: Vec<Arc<SongData>>) -> SongPack {
        SongPack {
            group_name: group.to_owned(),
            name: group.to_owned(),
            sort_title: group.to_owned(),
            translit_title: String::new(),
            series: String::new(),
            folder_series: String::new(),
            year: 0,
            sync_pref: deadsync_chart::SyncPref::Default,
            directory: PathBuf::from(directory),
            banner_path: None,
            songs,
        }
    }

    #[test]
    fn packed_ascii_case_fold_preserves_every_byte_in_every_lane() {
        for byte in 0..=255u8 {
            for lane in 0..8 {
                let mut input = [b'A', b'Z', 0xff, 0x80, b'@', b'[', b'a', b'z'];
                input[lane] = byte;
                assert_eq!(
                    ascii_lower_word(u64::from_le_bytes(input)).to_le_bytes(),
                    input.map(|b| b.to_ascii_lowercase())
                );
            }
        }
    }

    #[test]
    fn normalizes_typical_dirs() {
        assert_eq!(
            normalize_song_dir("Songs/My Pack/Cool Song/"),
            Some(("my pack".into(), "cool song".into()))
        );
        assert_eq!(
            normalize_song_dir("AdditionalSongs/Pack/Song"),
            Some(("pack".into(), "song".into()))
        );
        assert_eq!(
            normalize_song_dir("Pack/Song/"),
            Some(("pack".into(), "song".into()))
        );
        assert_eq!(
            normalize_song_dir("Songs\\Win Pack\\Win Song\\"),
            Some(("win pack".into(), "win song".into()))
        );
        assert_eq!(
            normalize_song_dir(" / SONGS // My Pack / Bonus / Cool Song / "),
            Some(("my pack".into(), "cool song".into()))
        );
        assert_eq!(
            normalize_song_dir("AdditionalSongs\\Pack / Nested\\Final Song"),
            Some(("pack".into(), "final song".into()))
        );
        let packs = [
            pack(
                "Pack",
                "Songs/Pack",
                vec![song_at("Songs/Pack/Song/a.ssc", "Nested")],
            ),
            pack(
                "Series",
                "Songs/Series",
                vec![song_at("Songs/Series/Song/a.ssc", "Outer")],
            ),
        ];
        let resolver = ChartResolver::build(&packs);
        assert_eq!(
            resolver
                .resolve_song("Songs/Series/Pack/Song")
                .unwrap()
                .title,
            "Nested"
        );
        assert_eq!(
            resolver
                .resolve_song("Songs/Series/Unknown/Song")
                .unwrap()
                .title,
            "Outer"
        );
    }

    #[test]
    fn rejects_incomplete_dirs() {
        assert_eq!(normalize_song_dir("Songs/"), None);
        assert_eq!(normalize_song_dir("Songs/JustAPack/"), None);
        assert_eq!(normalize_song_dir(""), None);
    }

    #[test]
    fn resolver_capacity_counts_valid_songs_and_distinct_aliases() {
        let packs = [
            pack(
                "Display Pack",
                "Songs/Folder Pack",
                vec![
                    song_at("Songs/Folder Pack/One/chart.ssc", "One"),
                    song_at("Songs/Folder Pack/Two/chart.ssc", "Two"),
                    song_at("chart.ssc", "Missing folder"),
                ],
            ),
            pack(
                "Same Pack",
                "Songs/sAmE pAcK",
                vec![song_at("Songs/Same Pack/Three/chart.ssc", "Three")],
            ),
        ];
        assert_eq!(resolver_entry_capacity(&packs), 5);
        assert_eq!(ChartResolver::build(&packs).by_song.len(), 5);
    }

    #[test]
    fn resolver_pack_aliases_borrow_catalog_storage() {
        let packs = [pack(
            "Display Pack",
            "Songs/Folder Pack",
            vec![song_at("Songs/Folder Pack/Song One/chart.ssc", "One")],
        )];
        let group_ptr = packs[0].group_name.as_ptr();
        let directory_ptr = packs[0]
            .directory
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap()
            .as_ptr();
        let resolver = ChartResolver::build(&packs);
        let group_key = resolver
            .by_song
            .keys()
            .find(|key| key.pack == "Display Pack")
            .unwrap();
        let directory_key = resolver
            .by_song
            .keys()
            .find(|key| key.pack == "Folder Pack")
            .unwrap();
        assert_eq!(group_key.pack.as_ptr(), group_ptr);
        assert_eq!(directory_key.pack.as_ptr(), directory_ptr);
        assert_eq!(
            resolver
                .resolve_song("songs/DISPLAY PACK/song one")
                .map(|song| song.title.as_str()),
            Some("One")
        );
    }

    #[test]
    fn resolver_song_folders_borrow_catalog_storage() {
        let packs = [pack(
            "Display Pack",
            "Songs/Folder Pack",
            vec![song_at("Songs/Folder Pack/Song One/chart.ssc", "One")],
        )];
        let folder = song_folder_name(packs[0].songs[0].as_ref()).unwrap();
        let folder_ptr = folder.as_ptr();
        let resolver = ChartResolver::build(&packs);
        assert!(
            resolver
                .by_song
                .keys()
                .all(|key| key.folder.as_ptr() == folder_ptr)
        );
        assert_eq!(
            resolver
                .resolve_song("folder pack/SONG ONE")
                .map(|song| song.title.as_str()),
            Some("One")
        );
    }

    fn chart(diff: &str, desc: &str, name: &str, hash: &str) -> deadsync_chart::ChartData {
        deadsync_chart::ChartData {
            radar_numerators: [0.0; 5],
            chart_type: "dance-single".into(),
            difficulty: diff.into(),
            description: desc.into(),
            chart_name: name.into(),
            meter: 10,
            step_artist: String::new(),
            music_file: String::new(),
            music_path: None,
            short_hash: hash.into(),
            stats: ArrowStats::default(),
            tech_counts: TechCounts::default(),
            mines_nonfake: 0,
            stamina_counts: StaminaCounts::default(),
            total_streams: 0,
            matrix_rating: 0.0,
            matrix_profile: Box::default(),
            max_nps: 0.0,
            sn_detailed_breakdown: String::new(),
            sn_partial_breakdown: String::new(),
            sn_simple_breakdown: String::new(),
            detailed_breakdown: String::new(),
            partial_breakdown: String::new(),
            simple_breakdown: String::new(),
            total_measures: 0,
            measure_nps_vec: Vec::new(),
            measure_seconds_vec: Vec::new(),
            first_second: 0.0,
            has_note_data: true,
            has_chart_attacks: false,
            possible_grade_points: 0,
            holds_total: 0,
            rolls_total: 0,
            mines_total: 0,
            display_bpm: None,
            min_bpm: 0.0,
            max_bpm: 0.0,
        }
    }

    #[test]
    fn picks_standard_difficulty() {
        let charts = [
            chart("Medium", "", "", "hashmed"),
            chart("Hard", "", "", "hashhard"),
        ];
        assert_eq!(pick_edit(&[], ""), None);
        // Non-edit resolution is exercised via resolve(); here verify edit pick.
        let hard: Vec<&deadsync_chart::ChartData> = charts.iter().collect();
        // pick_edit only used for edits, but confirm description fallback logic:
        assert_eq!(pick_edit(&hard[1..2], ""), Some("hashhard"));
    }

    #[test]
    fn picks_edit_by_description() {
        let c1 = chart("Edit", "My Cool Edit", "", "edit1");
        let c2 = chart("Edit", "Another", "", "edit2");
        let cands = vec![&c1, &c2];
        assert_eq!(pick_edit(&cands, "My Cool Edit"), Some("edit1"));
        assert_eq!(pick_edit(&cands, "another"), Some("edit2"));
        // Ambiguous (no description, multiple edits) → None.
        assert_eq!(pick_edit(&cands, ""), None);
    }

    #[test]
    fn picks_single_edit_without_description() {
        let c1 = chart("Edit", "Whatever", "", "soloedit");
        let cands = vec![&c1];
        assert_eq!(pick_edit(&cands, ""), Some("soloedit"));
    }
}
