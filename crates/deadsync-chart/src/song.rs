use crate::chart::{ChartData, ChartDisplayBpm};
pub use deadsync_core::timing::SyncPref;
use std::cmp::Ordering;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const ITG_SYNC_OFFSET_SECONDS: f32 = -0.009;

#[inline(always)]
#[must_use]
pub const fn resolve_sync_pref(pref: SyncPref, default: SyncPref) -> SyncPref {
    match pref {
        SyncPref::Default => default,
        SyncPref::Null => SyncPref::Null,
        SyncPref::Itg => SyncPref::Itg,
    }
}

#[inline(always)]
#[must_use]
pub const fn sync_pref_offset(pref: SyncPref, default: SyncPref) -> f32 {
    match resolve_sync_pref(pref, default) {
        SyncPref::Itg => ITG_SYNC_OFFSET_SECONDS,
        SyncPref::Default | SyncPref::Null => 0.0,
    }
}

#[must_use]
pub fn format_display_bpm_range(range: Option<(f64, f64)>, music_rate: f32) -> String {
    let mut out = String::new();
    format_display_bpm_range_into(range, music_rate, &mut out);
    out
}

/// Format into reusable storage, replacing its previous contents.
pub fn format_display_bpm_range_into(range: Option<(f64, f64)>, music_rate: f32, out: &mut String) {
    out.clear();
    let Some((lo, hi)) = range else {
        return;
    };
    let rate = if music_rate.is_finite() && music_rate > 0.0 {
        music_rate
    } else {
        1.0
    };
    let lo = lo * f64::from(rate);
    let hi = hi * f64::from(rate);
    let use_decimals = (rate - 1.0).abs() > 0.001;
    let equal = (lo - hi).abs() < 1.0e-6;
    out.reserve(if equal { 8 } else { 19 });
    if equal {
        write_display_bpm(out, lo, use_decimals);
    } else {
        write_display_bpm(out, lo.min(hi), use_decimals);
        out.push_str(" - ");
        write_display_bpm(out, lo.max(hi), use_decimals);
    }
}

fn write_display_bpm(out: &mut String, value: f64, use_decimals: bool) {
    // Even a carry to six digits plus ".0" fits the eight reserved bytes.
    if value > 0.0 && value < 100_000.0 {
        let mut decimal = deadlib_text::Decimal::new();
        if !use_decimals {
            out.push_str(decimal.unsigned(u64::from(value.round_ties_even() as u32)));
            return;
        }

        let scaled = value * 10.0;
        let rounded = scaled.round_ties_even();
        // Multiplication can round onto a half-integer from either side.
        // In that case format the original value to avoid double rounding.
        if (scaled - rounded).abs() != 0.5 {
            let tenths = rounded as u32;
            out.push_str(decimal.unsigned(u64::from(tenths / 10)));
            let digit = (tenths % 10) as u8;
            if digit != 0 {
                out.push('.');
                out.push(char::from(b'0' + digit));
            }
            return;
        }
    }

    if use_decimals {
        write!(out, "{value:.1}").expect("writing to a String cannot fail");
        if out.ends_with(".0") {
            out.truncate(out.len() - 2);
        }
    } else {
        write!(out, "{value:.0}").expect("writing to a String cannot fail");
    }
}

pub const STANDARD_DIFFICULTY_NAMES: [&str; 5] =
    ["Beginner", "Easy", "Medium", "Hard", "Challenge"];
pub const STANDARD_DIFFICULTY_COUNT: usize = STANDARD_DIFFICULTY_NAMES.len();

#[inline(always)]
#[must_use]
pub fn standard_difficulty_index(difficulty_name: &str) -> Option<usize> {
    // These fixed names contain only ASCII letters. Folding their case bit
    // cannot turn punctuation or non-ASCII bytes into a matching letter.
    match difficulty_name.as_bytes() {
        [a, b, c, d] => match [a | 0x20, b | 0x20, c | 0x20, d | 0x20] {
            [b'e', b'a', b's', b'y'] => Some(1),
            [b'h', b'a', b'r', b'd'] => Some(3),
            _ => None,
        },
        [a, b, c, d, e, f] if matches!(*a, b'm' | b'M') => {
            ([a | 0x20, b | 0x20, c | 0x20, d | 0x20, e | 0x20, f | 0x20] == *b"medium")
                .then_some(2)
        }
        [a, b, c, d, e, f, g, h] if matches!(*a, b'b' | b'B') => ([
            a | 0x20,
            b | 0x20,
            c | 0x20,
            d | 0x20,
            e | 0x20,
            f | 0x20,
            g | 0x20,
            h | 0x20,
        ] == *b"beginner")
            .then_some(0),
        [a, b, c, d, e, f, g, h, i] if matches!(*a, b'c' | b'C') => ([
            a | 0x20,
            b | 0x20,
            c | 0x20,
            d | 0x20,
            e | 0x20,
            f | 0x20,
            g | 0x20,
            h | 0x20,
            i | 0x20,
        ] == *b"challenge")
            .then_some(4),
        _ => None,
    }
}

#[inline]
#[must_use]
pub fn chart_ix_for_steps_index(
    standard_charts: &[Option<usize>; STANDARD_DIFFICULTY_COUNT],
    steps_index: usize,
    edits_sorted: &[usize],
) -> Option<usize> {
    if steps_index < STANDARD_DIFFICULTY_COUNT {
        return standard_charts[steps_index];
    }

    let edit_index = steps_index - STANDARD_DIFFICULTY_COUNT;
    edits_sorted.get(edit_index).copied()
}

#[inline]
fn lowercase_cmp(left: &str, right: &str) -> Ordering {
    let mut offset = 0;
    for (&a, &b) in left.as_bytes().iter().zip(right.as_bytes()) {
        if !a.is_ascii() || !b.is_ascii() {
            break;
        }
        match a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()) {
            Ordering::Equal => offset += 1,
            different => return different,
        }
    }
    if offset == left.len().min(right.len()) {
        return left.len().cmp(&right.len());
    }
    // The skipped prefix is ASCII on both sides, so these are UTF-8 boundaries.
    left[offset..]
        .chars()
        .flat_map(char::to_lowercase)
        .cmp(right[offset..].chars().flat_map(char::to_lowercase))
}

#[inline]
fn edit_chart_cmp(left: &ChartData, right: &ChartData) -> Ordering {
    left.meter
        .cmp(&right.meter)
        .then_with(|| left.stats.total_steps.cmp(&right.stats.total_steps))
        .then_with(|| lowercase_cmp(&left.description, &right.description))
}

#[inline(always)]
fn is_edit_chart(chart: &ChartData, chart_type: &str) -> bool {
    // Reject unequal types cheaply, then test the fixed four-letter marker.
    chart.chart_type.len() == chart_type.len()
        && matches!(chart.difficulty.as_bytes(), [a, b, c, d]
            if [a | 0x20, b | 0x20, c | 0x20, d | 0x20] == *b"edit")
        && chart.chart_type.eq_ignore_ascii_case(chart_type)
}

#[derive(Clone, Debug)]
pub enum SongBackgroundChangeTarget {
    File(PathBuf),
    Animation(String),
    NoSongBg,
    Random,
}

#[derive(Clone, Debug)]
pub struct SongBackgroundChange {
    pub start_beat: f32,
    pub target: SongBackgroundChangeTarget,
    pub rate: f32,
    pub effect: String,
    pub file2: Option<PathBuf>,
    pub transition: String,
    pub color1: Option<[f32; 4]>,
    pub color2: Option<[f32; 4]>,
}

impl SongBackgroundChange {
    #[must_use]
    pub const fn new(start_beat: f32, target: SongBackgroundChangeTarget) -> Self {
        Self {
            start_beat,
            target,
            rate: 1.0,
            effect: String::new(),
            file2: None,
            transition: String::new(),
            color1: None,
            color2: None,
        }
    }

    #[must_use]
    pub fn effect_is(&self, name: &str) -> bool {
        self.effect.eq_ignore_ascii_case(name)
    }

    #[must_use]
    pub fn transition_is(&self, name: &str) -> bool {
        self.transition.eq_ignore_ascii_case(name)
    }
}

#[derive(Clone, Debug)]
pub struct SongForegroundLuaChange {
    pub start_beat: f32,
    pub path: PathBuf,

    /// Authored FGCHANGES filename, used as the native root actor name.
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct SongForegroundChange {
    pub start_beat: f32,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct SongBackgroundLuaChange {
    pub start_beat: f32,
    pub path: PathBuf,
    /// Native logical source name, before case-insensitive file resolution.
    pub source: PathBuf,
    pub effect: String,
    pub color1: Option<[f32; 4]>,
    /// BackgroundDef caches are separate for each native background layer.
    pub layer: u8,
    /// Every activation of this cached owner, including repeated definitions.
    pub activations: Vec<SongBackgroundLuaActivation>,
}

#[derive(Clone, Debug)]
pub struct SongBackgroundLuaActivation {
    pub start_beat: f32,
    pub rate: f32,
    pub transition: String,
}

impl SongBackgroundLuaChange {
    pub fn new(start_beat: f32, path: PathBuf) -> Self {
        Self { start_beat, source: path.clone(), path, effect: String::new(), color1: None, layer: 0, activations: vec![SongBackgroundLuaActivation {
            start_beat, rate: 1.0, transition: String::new(),
        }] }
    }
}

#[derive(Clone, Debug)]
pub struct SongData {
    pub simfile_path: PathBuf,
    pub title: String,
    pub subtitle: String,
    pub translit_title: String,
    pub translit_subtitle: String,
    pub artist: String,
    pub translit_artist: String,
    pub genre: String,
    pub banner_path: Option<PathBuf>,
    pub background_path: Option<PathBuf>,
    pub background_changes: Vec<SongBackgroundChange>,
    pub background_layer2_changes: Vec<SongBackgroundChange>,
    pub foreground_changes: Vec<SongForegroundChange>,
    pub background_lua_changes: Vec<SongBackgroundLuaChange>,
    pub foreground_lua_changes: Vec<SongForegroundLuaChange>,
    pub has_lua: bool,
    pub cdtitle_path: Option<PathBuf>,
    pub music_path: Option<PathBuf>,
    pub display_bpm: String,
    pub offset: f32,
    pub sample_start: Option<f32>,
    pub sample_length: Option<f32>,
    pub min_bpm: f64,
    pub max_bpm: f64,
    pub normalized_bpms: String,
    /// Full global timing for Lua songs with pauses or warps, shared at song load.
    pub song_timing: Option<deadsync_rules::timing::TimingData>,
    /// Length of the music file in seconds (audio duration, including trailing silence).
    /// Mirrors `ITGmania`'s `Song::m_fMusicLengthSeconds` / `MusicLengthSeconds()` Lua.
    pub music_length_seconds: f32,
    /// First charted step second across the song, mirroring `ITGmania`'s
    /// `Song::GetFirstSecond()` selection behavior.
    pub first_second: f32,
    /// Song end in seconds based on the last note/hold or `#LASTSECONDHINT`.
    pub total_length_seconds: i32,
    /// Float-precision song end time used by graph scaling and preview helpers.
    pub precise_last_second_seconds: f32,
    /// First eligible note second before the fallback, hint and catalog offsets.
    /// Some(0.0) is a real note time; None means no chart contributes a bound.
    pub precise_note_first_second_seconds: Option<f32>,
    /// Last eligible note second before the absolute hint and catalog offsets.
    /// None means no chart contributes to the native whole-song note bound.
    pub precise_note_last_second_seconds: Option<f32>,
    /// Minimum song end in music seconds from SSC `#LASTSECONDHINT`; zero if absent.
    pub last_second_hint: f32,
    pub charts: Vec<ChartData>,
}

#[derive(Clone, Debug)]
pub struct SongPack {
    pub group_name: String,
    pub name: String,
    pub sort_title: String,
    pub translit_title: String,
    /// Series declared by the pack's `Pack.ini` metadata.
    pub series: String,
    /// Series implied by `Songs/Series/Pack/Song` directory nesting.
    pub folder_series: String,
    pub year: i32,
    pub sync_pref: SyncPref,
    pub directory: PathBuf,
    pub banner_path: Option<PathBuf>,
    pub songs: Vec<Arc<SongData>>,
}

impl SongData {
    #[inline(always)]
    fn is_video_path(path: &Path) -> bool {
        path.extension()
            .is_some_and(|ext| is_video_extension(ext.as_encoded_bytes()))
    }

    #[inline(always)]
    fn active_background_change(&self, beat: f32) -> Option<&SongBackgroundChange> {
        let mut active = None;
        for change in &self.background_changes {
            if change.start_beat > beat {
                break;
            }
            active = Some(change);
        }
        active
    }

    #[inline(always)]
    fn active_foreground_change(&self, beat: f32) -> Option<&SongForegroundChange> {
        let mut active = None;
        for change in &self.foreground_changes {
            if change.start_beat > beat {
                break;
            }
            active = Some(change);
        }
        active
    }

    #[inline(always)]
    fn fallback_background_path(&self, allow_video: bool) -> Option<&PathBuf> {
        let path = self.background_path.as_ref()?;
        if !path.is_file() {
            return None;
        }
        if allow_video || !Self::is_video_path(path) {
            Some(path)
        } else {
            None
        }
    }

    /// Float-precision song end time used by graph scaling.
    ///
    /// Mirrors `ITGmania`'s `Song::GetLastSecond()` chart-selection behavior:
    /// if any non-Edit chart exists, ignore Edit charts for song length.
    #[must_use]
    pub fn precise_last_second(&self) -> f32 {
        let fallback = self.total_length_seconds.max(0) as f32;
        self.precise_last_second_seconds.max(fallback)
    }

    #[inline(always)]
    #[must_use]
    pub const fn precise_first_second(&self) -> f32 {
        if self.first_second.is_finite() {
            self.first_second
        } else {
            0.0
        }
    }

    #[must_use]
    pub fn display_title(&self, translit: bool) -> &str {
        if translit && !self.translit_title.trim().is_empty() {
            self.translit_title.as_str()
        } else {
            self.title.as_str()
        }
    }

    #[must_use]
    pub fn display_subtitle(&self, translit: bool) -> &str {
        if translit && !self.translit_subtitle.trim().is_empty() {
            self.translit_subtitle.as_str()
        } else {
            self.subtitle.as_str()
        }
    }

    #[must_use]
    pub fn display_full_title(&self, translit: bool) -> String {
        let title = self.display_title(translit);
        let subtitle = self.display_subtitle(translit);
        if subtitle.trim().is_empty() {
            title.to_string()
        } else {
            [title, " ", subtitle].concat()
        }
    }

    /// Whether this song is tagged as not allowing `CMod`.
    ///
    /// Event organizers mark such charts by putting "no cmod" somewhere in the
    /// title or subtitle. Matching is case-insensitive and spans the combined
    /// title + subtitle so the tag is found regardless of which field carries
    /// it. Used by the player-options "No `CMod` alternative" auto-switch.
    #[must_use]
    pub fn is_no_cmod(&self) -> bool {
        let contains = |text: &str| {
            text.as_bytes().windows(b"no cmod".len()).any(|window| {
                let prefix = u32::from_le_bytes(window[..4].try_into().unwrap());
                // Clear the ASCII case bit in letters, keeping the space exact.
                prefix & u32::from_le_bytes([0xdf, 0xdf, 0xff, 0xdf])
                    == u32::from_le_bytes(*b"NO C")
                    && window[4..].eq_ignore_ascii_case(b"mod")
            })
        };
        if contains(&self.title) {
            return true;
        }
        if self.subtitle.trim().is_empty() {
            return false;
        }
        contains(&self.subtitle)
            || (self
                .title
                .as_bytes()
                .get(self.title.len().wrapping_sub(2)..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(b"no"))
                && self
                    .subtitle
                    .as_bytes()
                    .get(..4)
                    .is_some_and(|head| head.eq_ignore_ascii_case(b"cmod")))
    }

    #[must_use]
    pub fn has_standard_difficulty(&self, chart_type: &str, difficulty_index: usize) -> bool {
        self.standard_chart(chart_type, difficulty_index).is_some()
    }

    #[inline]
    fn standard_chart(&self, chart_type: &str, difficulty_index: usize) -> Option<&ChartData> {
        // Keep the full comparisons out of the scan for matching lengths.
        #[inline(never)]
        fn matches(chart: &ChartData, chart_type: &str, difficulty_index: usize) -> bool {
            standard_difficulty_index(&chart.difficulty) == Some(difficulty_index)
                && (chart.chart_type == chart_type
                    || chart.chart_type.eq_ignore_ascii_case(chart_type))
        }

        let target = STANDARD_DIFFICULTY_NAMES.get(difficulty_index)?;
        self.charts.iter().find(|chart| {
            chart.chart_type.len() == chart_type.len()
                && chart.difficulty.len() == target.len()
                && matches(chart, chart_type, difficulty_index)
        })
    }

    #[must_use]
    pub fn edit_charts_sorted(&self, chart_type: &str) -> Vec<&ChartData> {
        let mut edits = self
            .charts
            .iter()
            .filter(|chart| is_edit_chart(chart, chart_type));
        let Some(first) = edits.next() else {
            return Vec::new();
        };
        let Some(second) = edits.next() else {
            return vec![first];
        };
        let mut sorted = deadlib_collection::SmallVec::<[&ChartData; 8]>::from_slice(&[first, second]);
        sorted.extend(edits);
        sorted.sort_by(|left, right| edit_chart_cmp(left, right));
        sorted.into_vec()
    }

    #[must_use]
    pub fn edit_chart_indices_sorted(&self, chart_type: &str) -> Vec<usize> {
        let mut edits = self
            .charts
            .iter()
            .enumerate()
            .filter_map(|(index, chart)| is_edit_chart(chart, chart_type).then_some(index));
        let Some(first) = edits.next() else {
            return Vec::new();
        };
        let mut indices = Vec::with_capacity(self.charts.len());
        indices.push(first);
        indices.extend(edits);
        indices.sort_by(|&left, &right| edit_chart_cmp(&self.charts[left], &self.charts[right]));
        indices
    }

    #[inline]
    fn edit_chart_index_cmp(&self, left: usize, right: usize) -> Ordering {
        edit_chart_cmp(&self.charts[left], &self.charts[right]).then_with(|| left.cmp(&right))
    }

    #[inline]
    fn first_edit_chart(&self, chart_type: &str) -> Option<&ChartData> {
        self.charts
            .iter()
            .enumerate()
            .filter(|(_, chart)| is_edit_chart(chart, chart_type))
            .min_by(|(left, _), (right, _)| self.edit_chart_index_cmp(*left, *right))
            .map(|(_, chart)| chart)
    }

    #[inline]
    #[must_use]
    pub fn standard_chart_indices(
        &self,
        chart_type: &str,
    ) -> [Option<usize>; STANDARD_DIFFICULTY_COUNT] {
        let mut out = [None; STANDARD_DIFFICULTY_COUNT];
        let mut remaining = STANDARD_DIFFICULTY_COUNT;
        for (chart_ix, chart) in self.charts.iter().enumerate() {
            if !chart.chart_type.eq_ignore_ascii_case(chart_type) {
                continue;
            }
            let Some(diff_ix) = standard_difficulty_index(&chart.difficulty) else {
                continue;
            };
            if out[diff_ix].is_none() {
                out[diff_ix] = Some(chart_ix);
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
        }
        out
    }

    #[inline]
    #[must_use]
    pub fn chart_for_steps_index(
        &self,
        chart_type: &str,
        steps_index: usize,
    ) -> Option<&ChartData> {
        if steps_index < STANDARD_DIFFICULTY_COUNT {
            return self.standard_chart(chart_type, steps_index);
        }

        self.edit_chart_for_index(chart_type, steps_index - STANDARD_DIFFICULTY_COUNT)
    }

    // Keep the edit selection scratch space out of standard slot lookups.
    fn edit_chart_for_index(&self, chart_type: &str, edit_index: usize) -> Option<&ChartData> {
        if edit_index == 0 {
            return self.first_edit_chart(chart_type);
        }
        if edit_index >= self.charts.len() {
            return None;
        }
        // Navigation needs one chart, not a fully sorted list. Keep ordinary
        // edit sets on the stack; unusually large sets may spill to the heap.
        let mut edits: deadlib_collection::SmallVec<[usize; 16]> = self
            .charts
            .iter()
            .enumerate()
            .filter_map(|(index, chart)| is_edit_chart(chart, chart_type).then_some(index))
            .collect();
        if edit_index >= edits.len() {
            return None;
        }
        // The original stable sort kept source order for equal keys. Include
        // that order explicitly so unstable selection chooses the same chart.
        let (_, selected, _) = edits.select_nth_unstable_by(edit_index, |left, right| {
            self.edit_chart_index_cmp(*left, *right)
        });
        Some(&self.charts[*selected])
    }

    #[inline]
    #[must_use]
    pub fn chart_music_path(&self, chart_type: &str, steps_index: usize) -> Option<&PathBuf> {
        self.chart_for_steps_index(chart_type, steps_index)
            .and_then(|chart| chart.music_path.as_ref())
    }

    /// Translate a catalog index to the standard difficulty slot or sorted edit slot.
    #[must_use]
    pub fn steps_index_for_chart_index(&self, chart_type: &str, index: usize) -> Option<usize> {
        let chart = self.charts.get(index)?;
        if !chart.chart_type.eq_ignore_ascii_case(chart_type) {
            return None;
        }
        if chart.difficulty.eq_ignore_ascii_case("edit") {
            return Some(self.edit_steps_index(chart_type, index));
        }
        standard_difficulty_index(&chart.difficulty)
    }

    fn edit_steps_index(&self, chart_type: &str, target_index: usize) -> usize {
        let rank = self
            .charts
            .iter()
            .enumerate()
            .filter(|(_, candidate)| is_edit_chart(candidate, chart_type))
            .filter(|(index, _)| self.edit_chart_index_cmp(*index, target_index).is_lt())
            .count();
        STANDARD_DIFFICULTY_COUNT + rank
    }

    #[must_use]
    pub fn steps_index_for_chart_hash(&self, chart_type: &str, chart_hash: &str) -> Option<usize> {
        let mut matching_type = self
            .charts
            .iter()
            .enumerate()
            .filter(|(_, chart)| chart.chart_type.eq_ignore_ascii_case(chart_type));
        let (first_index, chart) =
            matching_type.find(|(_, chart)| chart.short_hash == chart_hash)?;

        if let Some(index) = standard_difficulty_index(&chart.difficulty) {
            return Some(index);
        }
        if chart.difficulty.eq_ignore_ascii_case("edit") {
            let target_index = matching_type
                .filter(|(_, candidate)| {
                    candidate.difficulty.eq_ignore_ascii_case("edit")
                        && candidate.short_hash == chart_hash
                })
                .map(|(index, _)| index)
                .fold(first_index, |best, candidate| {
                    if self.edit_chart_index_cmp(candidate, best).is_lt() {
                        candidate
                    } else {
                        best
                    }
                });
            return Some(self.edit_steps_index(chart_type, target_index));
        }
        None
    }

    #[must_use]
    pub fn steps_len(&self, chart_type: &str) -> usize {
        STANDARD_DIFFICULTY_COUNT
            + self
                .charts
                .iter()
                .filter(|chart| is_edit_chart(chart, chart_type))
                .count()
    }

    /// Returns the last step index at this meter, in the same order used by
    /// `chart_for_steps_index`.
    #[must_use]
    pub fn steps_index_for_meter(&self, chart_type: &str, meter: u32) -> Option<usize> {
        let mut seen_standard = 0u8;
        let mut last_standard = None;
        let mut edits_through_meter = 0;
        let mut has_edit_at_meter = false;
        for chart in &self.charts {
            if !chart.chart_type.eq_ignore_ascii_case(chart_type) {
                continue;
            }
            if let Some(index) = standard_difficulty_index(&chart.difficulty) {
                let bit = 1 << index;
                // Standard slots take the first chart for each difficulty.
                if seen_standard & bit == 0 && chart.meter == meter {
                    last_standard = last_standard.max(Some(index));
                }
                seen_standard |= bit;
            } else if chart.difficulty.eq_ignore_ascii_case("edit") && chart.meter <= meter {
                edits_through_meter += 1;
                has_edit_at_meter |= chart.meter == meter;
            }
        }
        if has_edit_at_meter {
            // Meter is the primary edit sort key. The last matching edit is
            // preceded by all lower meters and every other edit at this meter.
            Some(STANDARD_DIFFICULTY_COUNT + edits_through_meter - 1)
        } else {
            last_standard
        }
    }

    #[inline]
    #[must_use]
    pub fn best_steps_index(
        &self,
        chart_type: &str,
        preferred_difficulty_index: usize,
    ) -> Option<usize> {
        let preferred = preferred_difficulty_index.min(STANDARD_DIFFICULTY_COUNT - 1);
        let mut best_standard = None;
        let mut best_distance = usize::MAX;
        let mut has_edit = false;
        for chart in &self.charts {
            if !chart.chart_type.eq_ignore_ascii_case(chart_type) {
                continue;
            }
            let Some(index) = standard_difficulty_index(&chart.difficulty) else {
                has_edit |= chart.difficulty.eq_ignore_ascii_case("edit");
                continue;
            };
            let distance = index.abs_diff(preferred);
            if distance == 0 {
                return Some(index);
            }
            if distance < best_distance
                || (distance == best_distance && best_standard.is_none_or(|best| index < best))
            {
                best_distance = distance;
                best_standard = Some(index);
            }
        }
        if best_standard.is_some() {
            return best_standard;
        }
        has_edit.then_some(STANDARD_DIFFICULTY_COUNT)
    }

    #[inline(always)]
    fn parse_display_bpm_tag(s: &str) -> Option<(f64, f64)> {
        let parse_pair = |a: &str, b: &str| -> Option<(f64, f64)> {
            let a = a.trim().parse::<f64>().ok()?;
            let b = b.trim().parse::<f64>().ok()?;
            Some((a.min(b), a.max(b)))
        };
        if let Some((a, b)) = s.split_once(':') {
            return parse_pair(a, b);
        }
        if let Some((a, b)) = s.split_once('-') {
            return parse_pair(a, b);
        }
        let v = s.parse::<f64>().ok()?;
        Some((v, v))
    }

    fn tagged_display_bpm_range(&self) -> Option<(f64, f64)> {
        let s = self.display_bpm.trim();
        if s.is_empty() || s == "*" {
            return None;
        }
        let (lo, hi) = Self::parse_display_bpm_tag(s)?;
        (lo.is_finite() && hi.is_finite() && lo > 0.0 && hi > 0.0).then_some((lo, hi))
    }

    #[must_use]
    pub fn display_bpm_range(&self) -> Option<(f64, f64)> {
        if let Some(range) = self.tagged_display_bpm_range() {
            return Some(range);
        }
        let lo = self.min_bpm;
        let hi = self.max_bpm;
        if lo.is_finite() && hi.is_finite() && lo > 0.0 && hi > 0.0 {
            Some((lo.min(hi), lo.max(hi)))
        } else {
            None
        }
    }

    /// Formats display BPM for UI text.
    ///
    /// Matches Simply Love's semantics by treating non-positive DISPLAYBPM values
    /// as invalid and falling back to actual BPM range.
    #[must_use]
    pub fn formatted_display_bpm(&self) -> String {
        format_display_bpm_range(self.display_bpm_range(), 1.0)
    }

    /// Returns (lo, hi) display BPM, checking the chart's `display_bpm` first,
    /// then falling back to the song-level `display_bpm`, then actual min/max.
    #[must_use]
    pub fn chart_display_bpm_range(&self, chart: Option<&ChartData>) -> Option<(f64, f64)> {
        if let Some(chart) = chart {
            match &chart.display_bpm {
                Some(ChartDisplayBpm::Specified { min, max }) => return Some((*min, *max)),
                Some(ChartDisplayBpm::Random) => return None,
                None => {}
            }
        }
        if let Some(range) = self.tagged_display_bpm_range() {
            return Some(range);
        }
        if let Some(chart) = chart {
            let lo = chart.min_bpm;
            let hi = chart.max_bpm;
            if lo.is_finite() && hi.is_finite() && lo > 0.0 && hi > 0.0 {
                return Some((lo.min(hi), lo.max(hi)));
            }
        }
        self.display_bpm_range()
    }

    #[must_use]
    pub fn display_bpm_pair_or(&self, chart: Option<&ChartData>, fallback: [f32; 2]) -> [f32; 2] {
        self.chart_display_bpm_range(chart)
            .map(|(lo, hi)| {
                let lo = lo as f32;
                let hi = hi as f32;
                if lo.is_finite() && hi.is_finite() && lo > 0.0 && hi > 0.0 {
                    [lo, hi]
                } else {
                    fallback
                }
            })
            .unwrap_or(fallback)
    }

    /// Formats display BPM for UI text, checking chart-level tag first.
    #[must_use]
    pub fn formatted_chart_display_bpm(&self, chart: Option<&ChartData>) -> String {
        format_display_bpm_range(self.chart_display_bpm_range(chart), 1.0)
    }

    #[must_use]
    pub fn active_background_path(&self, beat: f32) -> Option<&PathBuf> {
        match self
            .active_background_change(beat)
            .map(|change| &change.target)
        {
            Some(SongBackgroundChangeTarget::File(path)) => Some(path),
            Some(SongBackgroundChangeTarget::Animation(_)) => None,
            Some(SongBackgroundChangeTarget::NoSongBg) => None,
            Some(SongBackgroundChangeTarget::Random) => None,
            None => self.background_path.as_ref(),
        }
    }

    #[must_use]
    pub fn active_foreground_path(&self, beat: f32) -> Option<&PathBuf> {
        let path = &self.active_foreground_change(beat)?.path;
        path.is_file().then_some(path)
    }

    #[must_use]
    pub fn gameplay_background_path_for_change_ix(
        &self,
        next_background_change_ix: usize,
        allow_video: bool,
    ) -> Option<&PathBuf> {
        self.gameplay_background_path_for_changes(
            &self.background_changes,
            next_background_change_ix,
            allow_video,
        )
    }

    #[must_use]
    pub fn gameplay_background_path_for_changes<'a>(
        &'a self,
        background_changes: &'a [SongBackgroundChange],
        next_background_change_ix: usize,
        allow_video: bool,
    ) -> Option<&'a PathBuf> {
        let active_ix = next_background_change_ix
            .min(background_changes.len())
            .checked_sub(1);
        match active_ix
            .and_then(|ix| background_changes.get(ix))
            .map(|change| &change.target)
        {
            Some(SongBackgroundChangeTarget::File(path)) => {
                let exists = path.is_file();
                if exists && (allow_video || !Self::is_video_path(path)) {
                    Some(path)
                } else {
                    self.fallback_background_path(allow_video)
                        .or_else(|| exists.then_some(path))
                }
            }
            Some(SongBackgroundChangeTarget::Animation(_)) => {
                self.fallback_background_path(allow_video)
            }
            Some(SongBackgroundChangeTarget::Random) => self.fallback_background_path(allow_video),
            Some(SongBackgroundChangeTarget::NoSongBg) => None,
            None => self.fallback_background_path(allow_video),
        }
    }
}

#[inline(always)]
fn is_video_extension(bytes: &[u8]) -> bool {
    match bytes {
        [a, b, c] => matches!(
            &[
                a.to_ascii_lowercase(),
                b.to_ascii_lowercase(),
                c.to_ascii_lowercase()
            ],
            b"mp4" | b"avi" | b"f4v" | b"flv" | b"m4v" | b"mov" | b"ogv" | b"mkv" | b"mpg" | b"wmv"
        ),
        [a, b, c, d] => matches!(
            &[
                a.to_ascii_lowercase(),
                b.to_ascii_lowercase(),
                c.to_ascii_lowercase(),
                d.to_ascii_lowercase()
            ],
            b"webm" | b"mpeg"
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{ArrowStats, StaminaCounts, TechCounts};

    fn song_data() -> SongData {
        SongData {
            simfile_path: PathBuf::from("song.ssc"),
            title: "Original".to_string(),
            subtitle: "Mix".to_string(),
            translit_title: "Translit".to_string(),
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
            max_bpm: 180.0,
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

    fn chart_data() -> ChartData {
        ChartData {
            radar_numerators: [0.0; 5],
            chart_type: "dance-single".to_string(),
            difficulty: "Challenge".to_string(),
            description: String::new(),
            chart_name: String::new(),
            meter: 12,
            step_artist: String::new(),
            music_file: String::new(),
            music_path: None,
            short_hash: "hash".to_string(),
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
            min_bpm: 150.0,
            max_bpm: 210.0,
        }
    }

    fn chart_with_difficulty(difficulty: &str) -> ChartData {
        let mut chart = chart_data();
        chart.difficulty = difficulty.to_string();
        chart.short_hash = format!("{difficulty}-hash");
        chart
    }

    fn song_with_charts(difficulties: &[&str]) -> SongData {
        let mut song = song_data();
        song.charts = difficulties
            .iter()
            .map(|difficulty| chart_with_difficulty(difficulty))
            .collect();
        song
    }

    #[test]
    fn display_full_title_prefers_available_translit_parts() {
        let song = song_data();

        assert_eq!(song.display_full_title(false), "Original Mix");
        assert_eq!(song.display_full_title(true), "Translit Mix");
    }

    #[test]
    fn is_no_cmod_matches_title_or_subtitle_case_insensitively() {
        let mut song = song_data();
        assert!(!song.is_no_cmod());

        song.subtitle = "(NO CMOD)".to_string();
        assert!(song.is_no_cmod());

        song.subtitle = "Mix".to_string();
        song.title = "Hard Song [No CMod]".to_string();
        assert!(song.is_no_cmod());

        song.title = "Ends with no".to_string();
        song.subtitle = "cMoD crossover".to_string();
        assert!(song.is_no_cmod());

        song.title = "NØ CMOD".to_string();
        song.subtitle = "   ".to_string();
        assert!(!song.is_no_cmod());
    }

    #[test]
    fn display_bpm_uses_tag_before_actual_range() {
        let mut song = song_data();
        song.display_bpm = "200:100".to_string();

        assert_eq!(song.display_bpm_range(), Some((100.0, 200.0)));
        assert_eq!(song.formatted_display_bpm(), "100 - 200");
    }

    #[test]
    fn display_bpm_formatter_applies_music_rate() {
        assert_eq!(
            format_display_bpm_range(Some((100.0, 200.0)), 1.5),
            "150 - 300"
        );
        assert_eq!(
            format_display_bpm_range(Some((150.0, 150.0)), 1.25),
            "187.5"
        );
        assert_eq!(
            format_display_bpm_range(Some((200.0, 100.0)), f32::NAN),
            "100 - 200"
        );
        assert_eq!(format_display_bpm_range(None, 1.0), "");
    }

    #[test]
    fn display_bpm_matches_float_formatting_around_rounding_boundaries() {
        let mut out = String::from("previous label");
        for boundary in [
            0.0_f64, 0.05, 0.5, 44.5, 121.05, 121.15, 121.25, 121.5, 121.75, 999.95, 99_999.95,
            100_000.0,
        ] {
            for value in [boundary.next_down(), boundary, boundary.next_up()] {
                format_display_bpm_range_into(Some((value, value)), 1.0, &mut out);
                assert_eq!(out, format!("{value:.0}"));

                // Scale by a power of two to hit the exact neighboring floats.
                let bpm = value / 2.0;
                format_display_bpm_range_into(Some((bpm, bpm)), 2.0, &mut out);
                let expected = format!("{:.1}", bpm * 2.0);
                assert_eq!(out, expected.trim_end_matches(".0"));
            }
        }
    }

    #[test]
    fn display_bpm_pair_inherits_song_tag() {
        let mut song = song_data();
        song.display_bpm = "100:160".to_string();
        let mut chart = chart_data();

        assert_eq!(
            song.display_bpm_pair_or(Some(&chart), [60.0, 60.0]),
            [100.0, 160.0]
        );

        chart.display_bpm = Some(ChartDisplayBpm::Specified {
            min: 180.0,
            max: 120.0,
        });
        assert_eq!(
            song.display_bpm_pair_or(Some(&chart), [60.0, 60.0]),
            [180.0, 120.0]
        );

        chart.display_bpm = Some(ChartDisplayBpm::Random);
        assert_eq!(
            song.display_bpm_pair_or(Some(&chart), [60.0, 60.0]),
            [60.0, 60.0]
        );

        assert_eq!(song.display_bpm_pair_or(None, [60.0, 60.0]), [100.0, 160.0]);

        chart.display_bpm = None;
        song.display_bpm.clear();
        assert_eq!(
            song.display_bpm_pair_or(Some(&chart), [60.0, 60.0]),
            [150.0, 210.0]
        );
    }

    #[test]
    fn chart_display_bpm_prefers_song_tag_over_actual_range() {
        let mut song = song_data();
        song.display_bpm = "155".to_string();
        let mut chart = chart_data();
        chart.min_bpm = 155.0;
        chart.max_bpm = 620.0;

        assert_eq!(song.formatted_chart_display_bpm(Some(&chart)), "155");
    }

    #[test]
    fn meter_lookup_matches_reverse_step_order() {
        let mut song = song_with_charts(&[
            "Challenge", "Edit", "HARD", "challenge", "Easy", "eDiT", "Edit", "Medium",
            "Other", "Edit",
        ]);
        for (chart, meter) in song.charts.iter_mut().zip([10, 12, 9, 9, 9, 12, 8, 8, 13, 14]) {
            chart.meter = meter;
        }
        song.charts[9].chart_type = "dance-double".into();
        for chart_type in ["Dance-Single", "dance-double", "pump-single"] {
            for meter in 0..=15 {
                let expected = (0..song.steps_len(chart_type)).rev().find(|&index| {
                    song.chart_for_steps_index(chart_type, index)
                        .is_some_and(|chart| chart.meter == meter)
                });
                assert_eq!(song.steps_index_for_meter(chart_type, meter), expected);
            }
        }
    }

    #[test]
    fn chart_steps_index_returns_exact_standard_match() {
        let song = song_with_charts(&["Beginner", "Easy", "Medium", "Hard", "Challenge"]);

        assert_eq!(song.best_steps_index("dance-single", 4), Some(4));
        assert_eq!(
            song.chart_for_steps_index("dance-single", 4)
                .map(|chart| chart.difficulty.as_str()),
            Some("Challenge")
        );
    }

    #[test]
    fn edit_chart_index_sort_preserves_stable_ties() {
        let mut song = song_with_charts(&["Easy"]);
        for (description, hash) in [
            ("Zulu", "zulu"),
            ("same", "first-tie"),
            ("Alpha", "alpha"),
            ("Same", "second-tie"),
        ] {
            let mut edit = chart_with_difficulty("Edit");
            edit.meter = 10;
            edit.stats.total_steps = 100;
            edit.description = description.to_owned();
            edit.short_hash = hash.to_owned();
            song.charts.push(edit);
        }

        let indices = song.edit_chart_indices_sorted("dance-single");
        assert_eq!(
            indices
                .iter()
                .map(|&index| song.charts[index].short_hash.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "first-tie", "second-tie", "zulu"]
        );
    }

    #[test]
    fn standard_chart_slot_scan_preserves_first_matches() {
        let mut song = song_with_charts(&[
            "easy",
            "Beginner",
            "Medium",
            "Hard",
            "Challenge",
            "Easy",
            "Edit",
        ]);
        let mut other_type = chart_with_difficulty("Beginner");
        other_type.chart_type = "pump-single".to_owned();
        song.charts.insert(0, other_type);

        let expected = [Some(2), Some(1), Some(3), Some(4), Some(5)];
        assert_eq!(song.standard_chart_indices("dance-single"), expected);
        for chart_type in ["Dance-Single", "pump-single", "dance-double"] {
            for (slot, name) in STANDARD_DIFFICULTY_NAMES.iter().enumerate() {
                let first = song.charts.iter().find(|chart| {
                    chart.chart_type.eq_ignore_ascii_case(chart_type)
                        && chart.difficulty.eq_ignore_ascii_case(name)
                });
                assert_eq!(
                    song.chart_for_steps_index(chart_type, slot)
                        .map(std::ptr::from_ref),
                    first.map(std::ptr::from_ref)
                );
                assert_eq!(
                    song.has_standard_difficulty(chart_type, slot),
                    first.is_some()
                );
            }
            assert!(!song.has_standard_difficulty(chart_type, STANDARD_DIFFICULTY_COUNT));
        }
    }

    #[test]
    fn hash_lookup_scan_preserves_duplicate_edit_ranking() {
        let mut song = song_with_charts(&["Easy"]);
        for (meter, steps, description, hash) in [
            (12, 200, "late", "other"),
            (10, 180, "zeta", "duplicate"),
            (8, 220, "middle", "other-2"),
            (9, 140, "alpha", "duplicate"),
        ] {
            let mut edit = chart_with_difficulty("Edit");
            edit.meter = meter;
            edit.stats.total_steps = steps;
            edit.description = description.to_owned();
            edit.short_hash = hash.to_owned();
            song.charts.push(edit);
        }

        assert_eq!(
            song.steps_index_for_chart_hash("dance-single", "duplicate"),
            Some(STANDARD_DIFFICULTY_COUNT + 1)
        );
        for (index, chart) in song.charts.iter().enumerate() {
            let slot = song
                .steps_index_for_chart_index("dance-single", index)
                .unwrap();
            assert!(std::ptr::eq(
                song.chart_for_steps_index("dance-single", slot).unwrap(),
                chart
            ));
        }
        assert_eq!(song.steps_index_for_chart_index("dance-double", 0), None);
        assert_eq!(song.steps_index_for_chart_index("dance-single", 99), None);
    }

    #[test]
    fn chart_steps_index_returns_nearest_standard_match() {
        let song = song_with_charts(&["Beginner", "Easy", "Hard"]);

        assert_eq!(song.best_steps_index("dance-single", 4), Some(3));
        assert_eq!(song.best_steps_index("dance-single", 2), Some(1));
    }

    #[test]
    fn chart_steps_index_fallback_does_not_corrupt_preference() {
        let song_full = song_with_charts(&["Beginner", "Easy", "Medium", "Hard", "Challenge"]);
        let song_partial = song_with_charts(&["Beginner", "Easy", "Hard"]);
        let preferred = 4;
        let mut selected = 4;

        if let Some(index) = song_full.best_steps_index("dance-single", preferred) {
            selected = index;
        }
        assert_eq!(selected, 4);

        if let Some(index) = song_partial.best_steps_index("dance-single", preferred) {
            selected = index;
        }
        assert_eq!(selected, 3);

        if let Some(index) = song_full.best_steps_index("dance-single", preferred) {
            selected = index;
        }
        assert_eq!(selected, 4);
    }

    #[test]
    fn edit_chart_steps_follow_itg_difficulty_order_after_standard_slots() {
        let mut song = song_with_charts(&["Easy"]);
        let mut later = chart_with_difficulty("Edit");
        later.description = "Zeta".to_string();
        later.meter = 8;
        later.short_hash = "later-edit".to_string();
        let mut first = chart_with_difficulty("Edit");
        first.description = "alpha".to_string();
        first.meter = 9;
        first.short_hash = "first-edit".to_string();
        song.charts.push(later);
        song.charts.push(first);

        assert_eq!(
            song.steps_len("dance-single"),
            STANDARD_DIFFICULTY_COUNT + 2
        );
        assert_eq!(
            song.chart_for_steps_index("dance-single", STANDARD_DIFFICULTY_COUNT)
                .map(|chart| chart.short_hash.as_str()),
            Some("later-edit")
        );
        assert_eq!(
            song.steps_index_for_chart_hash("dance-single", "first-edit"),
            Some(STANDARD_DIFFICULTY_COUNT + 1)
        );
    }

    #[test]
    fn edit_chart_steps_use_tap_count_then_description_for_meter_ties() {
        let mut song = song_with_charts(&["Easy"]);
        let mut dense = chart_with_difficulty("Edit");
        dense.description = "Alpha".to_string();
        dense.meter = 9;
        dense.stats.total_steps = 200;
        dense.short_hash = "dense-edit".to_string();
        let mut sparse_zeta = chart_with_difficulty("Edit");
        sparse_zeta.description = "Zeta".to_string();
        sparse_zeta.meter = 9;
        sparse_zeta.stats.total_steps = 100;
        sparse_zeta.short_hash = "sparse-zeta".to_string();
        let mut sparse_alpha = chart_with_difficulty("Edit");
        sparse_alpha.description = "alpha".to_string();
        sparse_alpha.meter = 9;
        sparse_alpha.stats.total_steps = 100;
        sparse_alpha.short_hash = "sparse-alpha".to_string();
        song.charts.extend([dense, sparse_zeta, sparse_alpha]);

        let hashes: Vec<&str> = song
            .edit_charts_sorted("dance-single")
            .into_iter()
            .map(|chart| chart.short_hash.as_str())
            .collect();

        assert_eq!(hashes, ["sparse-alpha", "sparse-zeta", "dense-edit"]);
    }

    #[test]
    fn first_edit_fast_path_preserves_stable_tie_order() {
        let mut song = song_with_charts(&["Easy"]);
        let mut first = chart_with_difficulty("Edit");
        first.description = "Same".to_string();
        first.short_hash = "first".to_string();
        let mut second = first.clone();
        second.short_hash = "second".to_string();
        song.charts.extend([first, second]);

        assert_eq!(
            song.chart_for_steps_index("dance-single", STANDARD_DIFFICULTY_COUNT)
                .map(|chart| chart.short_hash.as_str()),
            Some("first")
        );
        assert_eq!(
            song.chart_for_steps_index("dance-single", STANDARD_DIFFICULTY_COUNT + 1)
                .map(|chart| chart.short_hash.as_str()),
            Some("second")
        );
    }

    #[test]
    fn active_background_change_tracks_beat_order() {
        let mut song = song_data();
        song.background_path = Some(PathBuf::from("base.png"));
        song.background_changes = vec![
            SongBackgroundChange::new(4.0, SongBackgroundChangeTarget::NoSongBg),
            SongBackgroundChange::new(
                8.0,
                SongBackgroundChangeTarget::File(PathBuf::from("later.png")),
            ),
        ];

        assert_eq!(
            song.active_background_path(3.0).map(PathBuf::as_path),
            Some(Path::new("base.png"))
        );
        assert_eq!(song.active_background_path(4.0), None);
        assert_eq!(
            song.active_background_path(9.0).map(PathBuf::as_path),
            Some(Path::new("later.png"))
        );
    }

    #[test]
    fn sync_pref_offset_uses_pack_pref_before_default() {
        assert_eq!(sync_pref_offset(SyncPref::Null, SyncPref::Itg), 0.0);
        assert_eq!(
            sync_pref_offset(SyncPref::Itg, SyncPref::Null),
            ITG_SYNC_OFFSET_SECONDS
        );
    }

    #[test]
    fn sync_pref_offset_uses_default_for_default_pack_pref() {
        assert_eq!(sync_pref_offset(SyncPref::Default, SyncPref::Null), 0.0);
        assert_eq!(
            sync_pref_offset(SyncPref::Default, SyncPref::Itg),
            ITG_SYNC_OFFSET_SECONDS
        );
    }
}
