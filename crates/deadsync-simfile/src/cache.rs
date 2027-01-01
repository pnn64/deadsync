use crate::song::SONG_ANALYSIS_MONO_THRESHOLD;
use bincode::Encode;
use deadlib_hash::xxh64;
use deadlib_os::listing::{Entry, EntryKind, FileStamp, Listing};
use deadsync_chart::{
    ArrowStats, ChartData, ChartDisplayBpm, GameplayChartData, MatrixRatingInput,
    SongBackgroundChange, SongBackgroundChangeTarget, SongBackgroundLuaChange, SongData,
    SongForegroundChange, SongForegroundLuaChange, StaminaCounts, TechCounts, notes::ParsedNote,
};
use deadsync_core::note::NoteType;
use deadsync_rules::judgment::HOLD_SCORE_HELD;
use deadsync_rules::timing::{
    ComboSegment, DelaySegment, FakeSegment, ScrollSegment, SpeedSegment, SpeedUnit, StopSegment,
    TickcountSegment, TimeSignatureSegment, TimingData, TimingSegments, WarpSegment,
    default_combos, default_tickcounts, default_time_signatures,
};
use std::fmt;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crate::folder::{FolderEntries, SongFolder};
use crate::song::{
    ParseSongOptions, SongAnalyzer, SongParseScratch, parse_song_data_file,
    parse_song_file_in_with_dir,
};

// Rebuild cached measure times and song bounds with the corrected clock origin.
pub const SONG_CACHE_VERSION: u8 = 80;
pub const SONG_CACHE_MAGIC: [u8; 8] = *b"DSCACHE1";
const MAX_SONG_CACHE_HEADER_BYTES: usize = 64 * 1024 * 1024;
const MAX_UNCHECKED_CACHE_HEADER_BYTES: u64 = 1024 * 1024;
/// The magic and the header's length.
const SONG_CACHE_PREFIX_BYTES: usize = 16;
/// Holds the header of most songs. Reading on into the chart payloads costs
/// much less than a second read.
const FIRST_SONG_CACHE_READ_BYTES: usize = 16 * 1024;

#[derive(Debug)]
pub enum SongCacheWriteError {
    DirectoryHash(std::io::Error),
    EncodeHeader,
    EncodePayload,
    CreateDir {
        path: PathBuf,
        source: std::io::Error,
    },
    CreateFile(std::io::Error),
    Write(std::io::Error),
}

impl fmt::Display for SongCacheWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DirectoryHash(error) => write!(f, "could not hash song directory: {error}"),
            Self::EncodeHeader => write!(f, "could not encode cache header"),
            Self::EncodePayload => write!(f, "could not encode chart payload"),
            Self::CreateDir { path, source } => {
                write!(f, "could not create cache directory {path:?}: {source}")
            }
            Self::CreateFile(error) => write!(f, "could not create cache file: {error}"),
            Self::Write(error) => write!(f, "could not write cache file: {error}"),
        }
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct CachedArrowStats {
        pub total_arrows: u32,
        pub left: u32,
        pub down: u32,
        pub up: u32,
        pub right: u32,
        pub total_steps: u32,
        pub jumps: u32,
        pub hands: u32,
        pub mines: u32,
        pub holds: u32,
        pub rolls: u32,
        pub lifts: u32,
        pub fakes: u32,
        pub holding: i32,
    }
}

impl From<&rssp::stats::ArrowStats> for CachedArrowStats {
    fn from(stats: &rssp::stats::ArrowStats) -> Self {
        Self {
            total_arrows: stats.total_arrows,
            left: stats.left,
            down: stats.down,
            up: stats.up,
            right: stats.right,
            total_steps: stats.total_steps,
            jumps: stats.jumps,
            hands: stats.hands,
            mines: stats.mines,
            holds: stats.holds,
            rolls: stats.rolls,
            lifts: stats.lifts,
            fakes: stats.fakes,
            holding: stats.holding,
        }
    }
}

impl From<CachedArrowStats> for ArrowStats {
    fn from(stats: CachedArrowStats) -> Self {
        Self {
            total_arrows: stats.total_arrows,
            left: stats.left,
            down: stats.down,
            up: stats.up,
            right: stats.right,
            total_steps: stats.total_steps,
            jumps: stats.jumps,
            hands: stats.hands,
            mines: stats.mines,
            holds: stats.holds,
            rolls: stats.rolls,
            lifts: stats.lifts,
            fakes: stats.fakes,
            holding: stats.holding,
        }
    }
}

bincode::wire_struct! {
    #[derive(Clone, Copy)]
    pub struct CachedTechCounts {
        pub crossovers: u32,
        pub half_crossovers: u32,
        pub full_crossovers: u32,
        pub footswitches: u32,
        pub up_footswitches: u32,
        pub down_footswitches: u32,
        pub sideswitches: u32,
        pub jacks: u32,
        pub brackets: u32,
        pub doublesteps: u32,
    }
}

impl From<&rssp::TechCounts> for CachedTechCounts {
    fn from(counts: &rssp::TechCounts) -> Self {
        Self {
            crossovers: counts.crossovers,
            half_crossovers: counts.half_crossovers,
            full_crossovers: counts.full_crossovers,
            footswitches: counts.footswitches,
            up_footswitches: counts.up_footswitches,
            down_footswitches: counts.down_footswitches,
            sideswitches: counts.sideswitches,
            jacks: counts.jacks,
            brackets: counts.brackets,
            doublesteps: counts.doublesteps,
        }
    }
}

impl From<CachedTechCounts> for TechCounts {
    fn from(counts: CachedTechCounts) -> Self {
        Self {
            crossovers: counts.crossovers,
            half_crossovers: counts.half_crossovers,
            full_crossovers: counts.full_crossovers,
            footswitches: counts.footswitches,
            up_footswitches: counts.up_footswitches,
            down_footswitches: counts.down_footswitches,
            sideswitches: counts.sideswitches,
            jacks: counts.jacks,
            brackets: counts.brackets,
            doublesteps: counts.doublesteps,
        }
    }
}

bincode::wire_struct! {
    #[derive(Clone, Copy, PartialEq)]
    pub struct CachedMatrixInput {
        pub effective_bpm: f64,
        pub measures: usize,
    }
}

impl From<rssp::matrix::MatrixRatingInput> for CachedMatrixInput {
    fn from(input: rssp::matrix::MatrixRatingInput) -> Self {
        Self {
            effective_bpm: input.effective_bpm,
            measures: input.measures,
        }
    }
}

impl From<CachedMatrixInput> for MatrixRatingInput {
    fn from(input: CachedMatrixInput) -> Self {
        Self {
            effective_bpm: input.effective_bpm,
            measures: input.measures,
        }
    }
}

bincode::wire_struct! {
    #[derive(Clone, Copy)]
    pub struct CachedStaminaCounts {
        pub anchors: u32,
        pub triangles: u32,
        pub boxes: u32,
        pub towers: u32,
        pub doritos: u32,
        pub hip_breakers: u32,
        pub copters: u32,
        pub spirals: u32,
        pub candles: u32,
        pub candle_percent: f64,
        pub staircases: u32,
        pub mono: u32,
        pub mono_percent: f64,
        pub sweeps: u32,
    }
}

impl From<&StaminaCounts> for CachedStaminaCounts {
    fn from(counts: &StaminaCounts) -> Self {
        Self {
            anchors: counts.anchors,
            triangles: counts.triangles,
            boxes: counts.boxes,
            towers: counts.towers,
            doritos: counts.doritos,
            hip_breakers: counts.hip_breakers,
            copters: counts.copters,
            spirals: counts.spirals,
            candles: counts.candles,
            candle_percent: counts.candle_percent,
            staircases: counts.staircases,
            mono: counts.mono,
            mono_percent: counts.mono_percent,
            sweeps: counts.sweeps,
        }
    }
}

impl From<CachedStaminaCounts> for StaminaCounts {
    fn from(counts: CachedStaminaCounts) -> Self {
        Self {
            anchors: counts.anchors,
            triangles: counts.triangles,
            boxes: counts.boxes,
            towers: counts.towers,
            doritos: counts.doritos,
            hip_breakers: counts.hip_breakers,
            copters: counts.copters,
            spirals: counts.spirals,
            candles: counts.candles,
            candle_percent: counts.candle_percent,
            staircases: counts.staircases,
            mono: counts.mono,
            mono_percent: counts.mono_percent,
            sweeps: counts.sweeps,
        }
    }
}

bincode::wire_enum! {
    #[derive(Clone)]
    pub enum SerializableSongBackgroundChangeTarget {
        0 => File(value: String),
        1 => Animation(value: String),
        2 => NoSongBg,
        3 => Random,
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct SerializableSongBackgroundChange {
        pub start_beat: f32,
        pub target: SerializableSongBackgroundChangeTarget,
        pub rate: f32,
        pub effect: String,
        pub file2: Option<String>,
        pub transition: String,
        pub color1: Option<[f32; 4]>,
        pub color2: Option<[f32; 4]>,
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct SerializableSongForegroundLuaChange {
        pub start_beat: f32,
        pub path: String,
        pub name: String,
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct SerializableSongForegroundChange {
        pub start_beat: f32,
        pub path: String,
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct SerializableSongBackgroundLuaChange {
        pub start_beat: f32,
        pub path: String,
        pub source: String,
        pub effect: String,
        pub color1: Option<[f32; 4]>,
        pub layer: u8,
        pub activations: Vec<SerializableSongBackgroundLuaActivation>,
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct SerializableSongBackgroundLuaActivation {
        pub start_beat: f32,
        pub rate: f32,
        pub transition: String,
    }
}

impl From<&SongBackgroundChange> for SerializableSongBackgroundChange {
    fn from(change: &SongBackgroundChange) -> Self {
        let target = match &change.target {
            SongBackgroundChangeTarget::File(path) => {
                SerializableSongBackgroundChangeTarget::File(path.to_string_lossy().into_owned())
            }
            SongBackgroundChangeTarget::Animation(name) => {
                SerializableSongBackgroundChangeTarget::Animation(name.clone())
            }
            SongBackgroundChangeTarget::NoSongBg => {
                SerializableSongBackgroundChangeTarget::NoSongBg
            }
            SongBackgroundChangeTarget::Random => SerializableSongBackgroundChangeTarget::Random,
        };
        Self {
            start_beat: change.start_beat,
            target,
            rate: change.rate,
            effect: change.effect.clone(),
            file2: change
                .file2
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            transition: change.transition.clone(),
            color1: change.color1,
            color2: change.color2,
        }
    }
}

impl From<SongBackgroundChange> for SerializableSongBackgroundChange {
    fn from(change: SongBackgroundChange) -> Self {
        let target = match change.target {
            SongBackgroundChangeTarget::File(path) => {
                SerializableSongBackgroundChangeTarget::File(owned_path_string(path))
            }
            SongBackgroundChangeTarget::Animation(name) => {
                SerializableSongBackgroundChangeTarget::Animation(name)
            }
            SongBackgroundChangeTarget::NoSongBg => {
                SerializableSongBackgroundChangeTarget::NoSongBg
            }
            SongBackgroundChangeTarget::Random => SerializableSongBackgroundChangeTarget::Random,
        };
        Self {
            start_beat: change.start_beat,
            target,
            rate: change.rate,
            effect: change.effect,
            file2: change.file2.map(owned_path_string),
            transition: change.transition,
            color1: change.color1,
            color2: change.color2,
        }
    }
}

pub(crate) fn cache_background_changes(
    changes: Vec<SongBackgroundChange>,
) -> Vec<SerializableSongBackgroundChange> {
    if changes.is_empty() {
        return Vec::new();
    }
    changes
        .into_iter()
        .map(SerializableSongBackgroundChange::from)
        .collect()
}

fn owned_path_string(path: PathBuf) -> String {
    path.into_os_string()
        .into_string()
        .unwrap_or_else(|path| path.to_string_lossy().into_owned())
}

impl From<SerializableSongBackgroundChange> for SongBackgroundChange {
    fn from(change: SerializableSongBackgroundChange) -> Self {
        let target = match change.target {
            SerializableSongBackgroundChangeTarget::File(path) => {
                SongBackgroundChangeTarget::File(PathBuf::from(path))
            }
            SerializableSongBackgroundChangeTarget::Animation(name) => {
                SongBackgroundChangeTarget::Animation(name)
            }
            SerializableSongBackgroundChangeTarget::NoSongBg => {
                SongBackgroundChangeTarget::NoSongBg
            }
            SerializableSongBackgroundChangeTarget::Random => SongBackgroundChangeTarget::Random,
        };
        Self {
            start_beat: change.start_beat,
            target,
            rate: change.rate,
            effect: change.effect,
            file2: change.file2.map(PathBuf::from),
            transition: change.transition,
            color1: change.color1,
            color2: change.color2,
        }
    }
}

impl From<&SongForegroundLuaChange> for SerializableSongForegroundLuaChange {
    fn from(change: &SongForegroundLuaChange) -> Self {
        Self {
            start_beat: change.start_beat,
            path: change.path.to_string_lossy().into_owned(),
            name: change.name.clone(),
        }
    }
}

impl From<SerializableSongForegroundLuaChange> for SongForegroundLuaChange {
    fn from(change: SerializableSongForegroundLuaChange) -> Self {
        Self {
            start_beat: change.start_beat,
            path: PathBuf::from(change.path),
            name: change.name,
        }
    }
}

impl From<&SongForegroundChange> for SerializableSongForegroundChange {
    fn from(change: &SongForegroundChange) -> Self {
        Self {
            start_beat: change.start_beat,
            path: change.path.to_string_lossy().into_owned(),
        }
    }
}

impl From<SerializableSongForegroundChange> for SongForegroundChange {
    fn from(change: SerializableSongForegroundChange) -> Self {
        Self {
            start_beat: change.start_beat,
            path: PathBuf::from(change.path),
        }
    }
}

impl From<&SongBackgroundLuaChange> for SerializableSongBackgroundLuaChange {
    fn from(change: &SongBackgroundLuaChange) -> Self {
        Self {
            start_beat: change.start_beat,
            path: change.path.to_string_lossy().into_owned(),
            source: change.source.to_string_lossy().into_owned(),
            effect: change.effect.clone(),
            color1: change.color1,
            layer: change.layer,
            activations: change.activations.iter().map(|activation| SerializableSongBackgroundLuaActivation {
                start_beat: activation.start_beat, rate: activation.rate, transition: activation.transition.clone(),
            }).collect(),
        }
    }
}

impl From<SerializableSongBackgroundLuaChange> for SongBackgroundLuaChange {
    fn from(change: SerializableSongBackgroundLuaChange) -> Self {
        Self {
            start_beat: change.start_beat,
            path: PathBuf::from(change.path),
            source: PathBuf::from(change.source),
            effect: change.effect,
            color1: change.color1,
            layer: change.layer,
            activations: change.activations.into_iter().map(|activation| deadsync_chart::song::SongBackgroundLuaActivation {
                start_beat: activation.start_beat, rate: activation.rate, transition: activation.transition,
            }).collect(),
        }
    }
}

bincode::wire_unit_enum! {
    range;
    #[derive(Clone, Copy)]
    enum CachedSpeedUnit {
        Beats = 0,
        Seconds = 1,
    }
}

impl From<SpeedUnit> for CachedSpeedUnit {
    fn from(unit: SpeedUnit) -> Self {
        match unit {
            SpeedUnit::Beats => Self::Beats,
            SpeedUnit::Seconds => Self::Seconds,
        }
    }
}

impl From<CachedSpeedUnit> for SpeedUnit {
    fn from(unit: CachedSpeedUnit) -> Self {
        match unit {
            CachedSpeedUnit::Beats => Self::Beats,
            CachedSpeedUnit::Seconds => Self::Seconds,
        }
    }
}

bincode::wire_struct! {
    #[derive(Clone, Copy)]
    struct CachedSpeedSegment {
        beat: f32,
        ratio: f32,
        delay: f32,
        unit: CachedSpeedUnit,
    }
}

impl From<&SpeedSegment> for CachedSpeedSegment {
    fn from(segment: &SpeedSegment) -> Self {
        Self {
            beat: segment.beat,
            ratio: segment.ratio,
            delay: segment.delay,
            unit: segment.unit.into(),
        }
    }
}

impl From<CachedSpeedSegment> for SpeedSegment {
    fn from(segment: CachedSpeedSegment) -> Self {
        Self {
            beat: segment.beat,
            ratio: segment.ratio,
            delay: segment.delay,
            unit: segment.unit.into(),
        }
    }
}

bincode::wire_struct! {
    #[derive(Clone, Default)]
    pub struct CachedTimingSegments {
        beat0_offset_adjust: f32,
        bpms: Vec<(f32, f32)>,
        stops: Vec<(f32, f32)>,
        delays: Vec<(f32, f32)>,
        warps: Vec<(f32, f32)>,
        speeds: Vec<CachedSpeedSegment>,
        scrolls: Vec<(f32, f32)>,
        fakes: Vec<(f32, f32)>,
        time_signatures: Vec<(f32, i32, i32)>,
        tickcounts: Vec<(f32, u8)>,
        combos: Vec<(f32, u32, u32)>,
    }
}

impl From<&TimingSegments> for CachedTimingSegments {
    fn from(segments: &TimingSegments) -> Self {
        Self {
            beat0_offset_adjust: segments.beat0_offset_adjust,
            bpms: segments.bpms.clone(),
            stops: segments
                .stops
                .iter()
                .map(|seg| (seg.beat, seg.duration))
                .collect(),
            delays: segments
                .delays
                .iter()
                .map(|seg| (seg.beat, seg.duration))
                .collect(),
            warps: segments
                .warps
                .iter()
                .map(|seg| (seg.beat, seg.length))
                .collect(),
            speeds: segments
                .speeds
                .iter()
                .map(CachedSpeedSegment::from)
                .collect(),
            scrolls: segments
                .scrolls
                .iter()
                .map(|seg| (seg.beat, seg.ratio))
                .collect(),
            fakes: segments
                .fakes
                .iter()
                .map(|seg| (seg.beat, seg.length))
                .collect(),
            time_signatures: segments
                .time_signatures
                .iter()
                .map(|seg| (seg.beat, seg.numerator, seg.denominator))
                .collect(),
            tickcounts: segments
                .tickcounts
                .iter()
                .map(|seg| (seg.beat, seg.ticks))
                .collect(),
            combos: segments
                .combos
                .iter()
                .map(|seg| (seg.beat, seg.combo, seg.miss_combo))
                .collect(),
        }
    }
}

impl CachedTimingSegments {
    fn elapsed_segments_eq(&self, other: &Self) -> bool {
        self.beat0_offset_adjust.to_bits() == other.beat0_offset_adjust.to_bits()
            && pairs_bits_eq(&self.bpms, &other.bpms)
            && pairs_bits_eq(&self.stops, &other.stops)
            && pairs_bits_eq(&self.delays, &other.delays)
            && pairs_bits_eq(&self.warps, &other.warps)
    }

    fn meta_segments_eq(&self, other: &Self) -> bool {
        self.elapsed_segments_eq(other) && pairs_bits_eq(&self.fakes, &other.fakes)
    }

    // Song bounds query elapsed time only. Leave unrelated tables empty instead
    // of cloning them and building visual runtime caches that are discarded.
    #[inline(never)]
    fn elapsed_time_segments(&self) -> TimingSegments {
        TimingSegments {
            beat0_offset_adjust: self.beat0_offset_adjust,
            bpms: self.bpms.clone(),
            stops: self
                .stops
                .iter()
                .map(|&(beat, duration)| StopSegment { beat, duration })
                .collect(),
            delays: self
                .delays
                .iter()
                .map(|&(beat, duration)| DelaySegment { beat, duration })
                .collect(),
            warps: self
                .warps
                .iter()
                .map(|&(beat, length)| WarpSegment { beat, length })
                .collect(),
            fakes: Vec::new(),
            speeds: Vec::new(),
            scrolls: Vec::new(),
            time_signatures: Vec::new(),
            tickcounts: Vec::new(),
            combos: Vec::new(),
        }
    }

    pub(crate) fn from_rssp(
        segments: &rssp::timing::TimingSegments,
        time_signatures: Vec<(f32, i32, i32)>,
        tickcounts: Vec<(f32, u8)>,
        combos: Vec<(f32, u32, u32)>,
    ) -> Self {
        Self {
            beat0_offset_adjust: segments.beat0_offset_adjust,
            bpms: segments.bpms.clone(),
            stops: segments.stops.clone(),
            delays: segments.delays.clone(),
            warps: segments.warps.clone(),
            speeds: segments
                .speeds
                .iter()
                .map(|&(beat, ratio, delay, unit)| CachedSpeedSegment {
                    beat,
                    ratio,
                    delay,
                    unit: match unit {
                        rssp::timing::SpeedUnit::Beats => CachedSpeedUnit::Beats,
                        rssp::timing::SpeedUnit::Seconds => CachedSpeedUnit::Seconds,
                    },
                })
                .collect(),
            scrolls: segments.scrolls.clone(),
            fakes: segments.fakes.clone(),
            time_signatures,
            tickcounts,
            combos,
        }
    }

    pub(crate) fn from_rssp_owned(
        segments: Arc<rssp::timing::TimingSegments>,
        time_signatures: Vec<(f32, i32, i32)>,
        tickcounts: Vec<(f32, u8)>,
        combos: Vec<(f32, u32, u32)>,
    ) -> Self {
        let segments = match Arc::try_unwrap(segments) {
            Ok(segments) => segments,
            Err(segments) => {
                return Self::from_rssp(&segments, time_signatures, tickcounts, combos);
            }
        };
        Self {
            beat0_offset_adjust: segments.beat0_offset_adjust,
            bpms: segments.bpms,
            stops: segments.stops,
            delays: segments.delays,
            warps: segments.warps,
            speeds: segments
                .speeds
                .into_iter()
                .map(|(beat, ratio, delay, unit)| CachedSpeedSegment {
                    beat,
                    ratio,
                    delay,
                    unit: match unit {
                        rssp::timing::SpeedUnit::Beats => CachedSpeedUnit::Beats,
                        rssp::timing::SpeedUnit::Seconds => CachedSpeedUnit::Seconds,
                    },
                })
                .collect(),
            scrolls: segments.scrolls,
            fakes: segments.fakes,
            time_signatures,
            tickcounts,
            combos,
        }
    }
}

impl From<CachedTimingSegments> for TimingSegments {
    fn from(segments: CachedTimingSegments) -> Self {
        let time_signatures: Vec<TimeSignatureSegment> = segments
            .time_signatures
            .into_iter()
            .map(|(beat, numerator, denominator)| TimeSignatureSegment {
                beat,
                numerator,
                denominator,
            })
            .collect();
        Self {
            beat0_offset_adjust: segments.beat0_offset_adjust,
            bpms: segments.bpms,
            stops: segments
                .stops
                .into_iter()
                .map(|(beat, duration)| StopSegment { beat, duration })
                .collect(),
            delays: segments
                .delays
                .into_iter()
                .map(|(beat, duration)| DelaySegment { beat, duration })
                .collect(),
            warps: segments
                .warps
                .into_iter()
                .map(|(beat, length)| WarpSegment { beat, length })
                .collect(),
            speeds: segments
                .speeds
                .into_iter()
                .map(SpeedSegment::from)
                .collect(),
            scrolls: segments
                .scrolls
                .into_iter()
                .map(|(beat, ratio)| ScrollSegment { beat, ratio })
                .collect(),
            fakes: segments
                .fakes
                .into_iter()
                .map(|(beat, length)| FakeSegment { beat, length })
                .collect(),
            time_signatures: if time_signatures.is_empty() {
                default_time_signatures()
            } else {
                time_signatures
            },
            tickcounts: if segments.tickcounts.is_empty() {
                default_tickcounts()
            } else {
                segments
                    .tickcounts
                    .into_iter()
                    .map(|(beat, ticks)| TickcountSegment { beat, ticks })
                    .collect()
            },
            combos: if segments.combos.is_empty() {
                default_combos()
            } else {
                segments
                    .combos
                    .into_iter()
                    .map(|(beat, combo, miss_combo)| ComboSegment {
                        beat,
                        combo,
                        miss_combo,
                    })
                    .collect()
            },
        }
    }
}

bincode::wire_unit_enum! {
    range;
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum CachedNoteType {
        Tap = 0,
        Hold = 1,
        Roll = 2,
        Mine = 3,
        Lift = 4,
        Fake = 5,
    }
}

impl From<NoteType> for CachedNoteType {
    fn from(note_type: NoteType) -> Self {
        match note_type {
            NoteType::Tap => Self::Tap,
            NoteType::Hold => Self::Hold,
            NoteType::Roll => Self::Roll,
            NoteType::Mine => Self::Mine,
            NoteType::Lift => Self::Lift,
            NoteType::Fake => Self::Fake,
        }
    }
}

impl From<CachedNoteType> for NoteType {
    fn from(note_type: CachedNoteType) -> Self {
        match note_type {
            CachedNoteType::Tap => Self::Tap,
            CachedNoteType::Hold => Self::Hold,
            CachedNoteType::Roll => Self::Roll,
            CachedNoteType::Mine => Self::Mine,
            CachedNoteType::Lift => Self::Lift,
            CachedNoteType::Fake => Self::Fake,
        }
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct CachedParsedNote {
        pub player: u8,
        pub row_index: u32,
        pub column: u8,
        pub note_type: CachedNoteType,
        pub tail_row_index: Option<u32>,
    }
}

impl From<&ParsedNote> for CachedParsedNote {
    fn from(note: &ParsedNote) -> Self {
        Self {
            player: note.player,
            row_index: note.row_index as u32,
            column: note.column as u8,
            note_type: note.note_type.into(),
            tail_row_index: note.tail_row_index.map(|v| v as u32),
        }
    }
}

impl From<CachedParsedNote> for ParsedNote {
    fn from(note: CachedParsedNote) -> Self {
        Self {
            player: note.player,
            row_index: note.row_index as usize,
            column: note.column as usize,
            note_type: note.note_type.into(),
            tail_row_index: note.tail_row_index.map(|v| v as usize),
        }
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct CachedChartPayload {
        pub offset: f32,
        pub notes: Vec<u8>,
        pub parsed_notes: Vec<CachedParsedNote>,
        pub row_to_beat: Vec<f32>,
        pub timing_segments: CachedTimingSegments,
        pub chart_attacks: Option<String>,
    }
}

bincode::wire_struct! {
    encode;
    struct BorrowedCachedChartPayload<'a> {
        offset: f32,
        notes: &'a [u8],
        parsed_notes: &'a [CachedParsedNote],
        row_to_beat: &'a [f32],
        timing_segments: &'a CachedTimingSegments,
        chart_attacks: Option<&'a str>,
    }
}

impl<'a> From<&'a SerializableChartData> for BorrowedCachedChartPayload<'a> {
    fn from(chart: &'a SerializableChartData) -> Self {
        Self {
            offset: chart.offset,
            notes: &chart.notes,
            parsed_notes: &chart.parsed_notes,
            row_to_beat: &chart.row_to_beat,
            timing_segments: &chart.timing_segments,
            chart_attacks: chart.chart_attacks.as_deref(),
        }
    }
}

bincode::wire_struct! {
    #[derive(Clone, Copy)]
    pub struct CachedChartPayloadIndex {
        pub offset: u64,
        pub len: u64,
    }
}

bincode::wire_enum! {
    #[derive(Clone)]
    pub enum CachedChartDisplayBpm {
        0 => Specified { min: f64, max: f64 },
        1 => Random,
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct SerializableChartData {
        pub chart_type: String,
        pub difficulty: String,
        pub description: String,
        pub chart_name: String,
        pub meter: u32,
        pub step_artist: String,
        pub music_file: String,
        pub music_path: Option<String>,
        pub offset: f32,
        pub notes: Vec<u8>,
        pub parsed_notes: Vec<CachedParsedNote>,
        pub row_to_beat: Vec<f32>,
        pub timing_segments: CachedTimingSegments,
        pub short_hash: String,
        pub stats: CachedArrowStats,
        pub tech_counts: CachedTechCounts,
        pub mines_nonfake: u32,
        pub stamina_counts: CachedStaminaCounts,
        pub total_streams: u32,
        pub matrix_rating: f64,
        pub matrix_profile: Box<[CachedMatrixInput]>,
        pub max_nps: f64,
        pub sn_detailed_breakdown: String,
        pub sn_partial_breakdown: String,
        pub sn_simple_breakdown: String,
        pub detailed_breakdown: String,
        pub partial_breakdown: String,
        pub simple_breakdown: String,
        pub chart_attacks: Option<String>,
        pub total_measures: usize,
        pub measure_nps_vec: Vec<f64>,
        pub display_bpm: Option<CachedChartDisplayBpm>,
        pub min_bpm: f64,
        pub max_bpm: f64,
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct SerializableSongData {
        pub simfile_path: String,
        pub title: String,
        pub subtitle: String,
        pub translit_title: String,
        pub translit_subtitle: String,
        pub artist: String,
        pub translit_artist: String,
        pub genre: String,
        pub banner_path: Option<String>,
        pub background_path: Option<String>,
        pub background_changes: Vec<SerializableSongBackgroundChange>,
        pub background_layer2_changes: Vec<SerializableSongBackgroundChange>,
        pub foreground_changes: Vec<SerializableSongForegroundChange>,
        pub background_lua_changes: Vec<SerializableSongBackgroundLuaChange>,
        pub foreground_lua_changes: Vec<SerializableSongForegroundLuaChange>,
        pub has_lua: bool,
        pub cdtitle_path: Option<String>,
        pub music_path: Option<String>,
        pub display_bpm: String,
        pub offset: f32,
        pub sample_start: Option<f32>,
        pub sample_length: Option<f32>,
        pub min_bpm: f64,
        pub max_bpm: f64,
        pub normalized_bpms: String,
        pub song_timing: Option<CachedTimingSegments>,
        pub music_length_seconds: f32,
        pub first_second: f32,
        pub total_length_seconds: i32,
        pub precise_last_second_seconds: f32,
        pub precise_note_first_second_seconds: Option<f32>,
        pub precise_note_last_second_seconds: Option<f32>,
        pub last_second_hint: f32,
        pub native_steps: Vec<crate::song::NativeStep>,
        pub charts: Vec<SerializableChartData>,
    }
}

fn pairs_bits_eq(left: &[(f32, f32)], right: &[(f32, f32)]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(&(a0, a1), &(b0, b1))| a0.to_bits() == b0.to_bits() && a1.to_bits() == b1.to_bits())
}

/// Cache note endpoints before catalog preferences; fallback zero is not a note.
pub fn update_precise_song_bounds(song: &mut SerializableSongData) {
    let has_non_edit = song
        .charts
        .iter()
        .any(|chart| !chart.difficulty.eq_ignore_ascii_case("edit"));
    let mut first = f32::INFINITY;
    // ITGmania seeds Song::ReCalculateStepStatsAndLastSecond with the hint,
    // then extends it for later notes. It is an absolute music second, not a beat.
    let mut last = song.last_second_hint;
    let mut note_last = f32::NEG_INFINITY;
    let mut cached_timing: Option<(usize, TimingData)> = None;
    for (chart_index, chart) in song.charts.iter().enumerate() {
        if !song_length_chart_candidate(chart, has_non_edit) {
            continue;
        }

        let mut first_row: Option<usize> = None;
        let mut last_row: Option<usize> = None;
        for note in &chart.parsed_notes {
            let head_row = note.row_index as usize;
            let row = note.tail_row_index.unwrap_or(note.row_index) as usize;
            first_row = Some(first_row.map_or(head_row, |prev| prev.min(head_row)));
            last_row = Some(last_row.map_or(row, |prev| prev.max(row)));
        }

        let Some(row) = last_row else {
            continue;
        };
        if row == 0 {
            continue;
        }
        let Some(first_row) = first_row else {
            continue;
        };
        let Some(first_beat) = chart.row_to_beat.get(first_row).copied() else {
            continue;
        };
        let Some(beat) = chart.row_to_beat.get(row).copied() else {
            continue;
        };
        let reuse = cached_timing.as_ref().is_some_and(|(prev_ix, _)| {
            let prev = &song.charts[*prev_ix];
            prev.offset.to_bits() == chart.offset.to_bits()
                && prev.timing_segments.elapsed_segments_eq(&chart.timing_segments)
        });
        if !reuse {
            let timing_segments = chart.timing_segments.elapsed_time_segments();
            // Only the two resolved beats are queried; this temporary timing does
            // not need its own copy of the chart's full row table.
            let timing = TimingData::from_segments(-chart.offset, 0.0, &timing_segments, &[]);
            cached_timing = Some((chart_index, timing));
        }
        let timing = &cached_timing.as_ref().unwrap().1;
        let first_sec = timing.get_time_for_beat(first_beat);
        if first_sec.is_finite() {
            first = first.min(first_sec);
        }
        let sec = timing.get_time_for_beat(beat);
        if sec.is_finite() {
            note_last = note_last.max(sec);
            last = last.max(sec.max(0.0));
        }
    }

    song.precise_note_first_second_seconds = first.is_finite().then_some(first);
    song.first_second = if first.is_finite() && first < last {
        first
    } else {
        0.0
    };
    let fallback = song.total_length_seconds.max(0) as f32;
    song.precise_last_second_seconds = last.max(fallback);
    song.precise_note_last_second_seconds = note_last.is_finite().then_some(note_last);
}

fn song_length_chart_candidate(chart: &SerializableChartData, has_non_edit: bool) -> bool {
    if has_non_edit && chart.difficulty.eq_ignore_ascii_case("edit") {
        return false;
    }
    !chart.chart_type.eq_ignore_ascii_case("lights-cabinet")
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct CachedChartMeta {
        pub chart_type: String,
        pub difficulty: String,
        pub description: String,
        pub chart_name: String,
        pub meter: u32,
        pub step_artist: String,
        pub music_file: String,
        pub music_path: Option<String>,
        pub short_hash: String,
        pub stats: CachedArrowStats,
        pub radar_numerators: [f32; 5],
        pub tech_counts: CachedTechCounts,
        pub mines_nonfake: u32,
        pub stamina_counts: CachedStaminaCounts,
        pub total_streams: u32,
        pub matrix_rating: f64,
        pub matrix_profile: Box<[CachedMatrixInput]>,
        pub max_nps: f64,
        pub sn_detailed_breakdown: String,
        pub sn_partial_breakdown: String,
        pub sn_simple_breakdown: String,
        pub detailed_breakdown: String,
        pub partial_breakdown: String,
        pub simple_breakdown: String,
        pub total_measures: usize,
        pub measure_nps_vec: Vec<f64>,
        pub measure_seconds_vec: Vec<f32>,
        pub first_second: f32,
        pub has_note_data: bool,
        pub has_chart_attacks: bool,
        pub possible_grade_points: i32,
        pub holds_total: u32,
        pub rolls_total: u32,
        pub mines_total: u32,
        pub display_bpm: Option<CachedChartDisplayBpm>,
        pub min_bpm: f64,
        pub max_bpm: f64,
    }
}

bincode::wire_struct! {
    #[derive(Clone)]
    pub struct CachedSongMeta {
        pub simfile_path: String,
        pub title: String,
        pub subtitle: String,
        pub translit_title: String,
        pub translit_subtitle: String,
        pub artist: String,
        pub translit_artist: String,
        pub genre: String,
        pub banner_path: Option<String>,
        pub background_path: Option<String>,
        pub background_changes: Vec<SerializableSongBackgroundChange>,
        pub background_layer2_changes: Vec<SerializableSongBackgroundChange>,
        pub foreground_changes: Vec<SerializableSongForegroundChange>,
        pub background_lua_changes: Vec<SerializableSongBackgroundLuaChange>,
        pub foreground_lua_changes: Vec<SerializableSongForegroundLuaChange>,
        pub has_lua: bool,
        pub cdtitle_path: Option<String>,
        pub music_path: Option<String>,
        pub display_bpm: String,
        pub offset: f32,
        pub sample_start: Option<f32>,
        pub sample_length: Option<f32>,
        pub min_bpm: f64,
        pub max_bpm: f64,
        pub normalized_bpms: String,
        pub song_timing: Option<CachedTimingSegments>,
        pub music_length_seconds: f32,
        pub first_second: f32,
        pub total_length_seconds: i32,
        pub precise_last_second_seconds: f32,
        pub precise_note_first_second_seconds: Option<f32>,
        pub precise_note_last_second_seconds: Option<f32>,
        pub last_second_hint: f32,
        pub native_steps: Vec<crate::song::NativeStep>,
        pub charts: Vec<CachedChartMeta>,
    }
}

bincode::wire_struct! {
    pub struct CachedSong {
        pub cache_version: u8,
        pub rssp_version: String,
        pub mono_threshold: usize,
        pub directory_hash: u64,
        pub data: CachedSongMeta,
        pub chart_payloads: Vec<CachedChartPayloadIndex>,
    }
}

bincode::wire_struct! {
    encode;
    struct BorrowedCachedChartMeta<'a> {
        chart_type: &'a str,
        difficulty: &'a str,
        description: &'a str,
        chart_name: &'a str,
        meter: u32,
        step_artist: &'a str,
        music_file: &'a str,
        music_path: Option<&'a str>,
        short_hash: &'a str,
        stats: &'a CachedArrowStats,
        radar_numerators: [f32; 5],
        tech_counts: CachedTechCounts,
        mines_nonfake: u32,
        stamina_counts: CachedStaminaCounts,
        total_streams: u32,
        matrix_rating: f64,
        matrix_profile: &'a [CachedMatrixInput],
        max_nps: f64,
        sn_detailed_breakdown: &'a str,
        sn_partial_breakdown: &'a str,
        sn_simple_breakdown: &'a str,
        detailed_breakdown: &'a str,
        partial_breakdown: &'a str,
        simple_breakdown: &'a str,
        total_measures: usize,
        measure_nps_vec: &'a [f64],
        measure_seconds_vec: &'a [f32],
        first_second: f32,
        has_note_data: bool,
        has_chart_attacks: bool,
        possible_grade_points: i32,
        holds_total: u32,
        rolls_total: u32,
        mines_total: u32,
        display_bpm: Option<&'a CachedChartDisplayBpm>,
        min_bpm: f64,
        max_bpm: f64,
    }
}

enum BorrowedCachedCharts<'a> {
    Compute {
        charts: &'a [SerializableChartData],
        global_offset_seconds: f32,
    },
    Precomputed {
        charts: &'a [SerializableChartData],
        computed: &'a [ComputedCachedChartMeta],
    },
}

impl Encode for BorrowedCachedCharts<'_> {
    fn encode<E: bincode::enc::Encoder>(
        &self,
        encoder: &mut E,
    ) -> Result<(), bincode::error::EncodeError> {
        // Match Vec's length prefix and order without retaining computed metadata.
        match self {
            Self::Compute {
                charts,
                global_offset_seconds,
            } => {
                (charts.len() as u64).encode(encoder)?;
                let mut cached_timing: Option<(usize, TimingData)> = None;
                for (index, chart) in charts.iter().enumerate() {
                    let timing = reuse_or_build_meta_timing(
                        charts,
                        index,
                        *global_offset_seconds,
                        &mut cached_timing,
                    );
                    let computed = compute_cached_chart_meta_with_timing(chart, timing);
                    BorrowedCachedChartMeta::from_computed(chart, &computed).encode(encoder)?;
                }
            }
            Self::Precomputed { charts, computed } => {
                debug_assert_eq!(charts.len(), computed.len());
                (charts.len() as u64).encode(encoder)?;
                for (chart, meta) in charts.iter().zip(*computed) {
                    BorrowedCachedChartMeta::from_computed(chart, meta).encode(encoder)?;
                }
            }
        }
        Ok(())
    }
}

bincode::wire_struct! {
    encode;
    struct BorrowedCachedSongMeta<'a> {
        simfile_path: &'a str,
        title: &'a str,
        subtitle: &'a str,
        translit_title: &'a str,
        translit_subtitle: &'a str,
        artist: &'a str,
        translit_artist: &'a str,
        genre: &'a str,
        banner_path: Option<&'a str>,
        background_path: Option<&'a str>,
        background_changes: &'a [SerializableSongBackgroundChange],
        background_layer2_changes: &'a [SerializableSongBackgroundChange],
        foreground_changes: &'a [SerializableSongForegroundChange],
        background_lua_changes: &'a [SerializableSongBackgroundLuaChange],
        foreground_lua_changes: &'a [SerializableSongForegroundLuaChange],
        has_lua: bool,
        cdtitle_path: Option<&'a str>,
        music_path: Option<&'a str>,
        display_bpm: &'a str,
        offset: f32,
        sample_start: Option<f32>,
        sample_length: Option<f32>,
        min_bpm: f64,
        max_bpm: f64,
        normalized_bpms: &'a str,
        song_timing: Option<&'a CachedTimingSegments>,
        music_length_seconds: f32,
        first_second: f32,
        total_length_seconds: i32,
        precise_last_second_seconds: f32,
        precise_note_first_second_seconds: Option<f32>,
        precise_note_last_second_seconds: Option<f32>,
        last_second_hint: f32,
        native_steps: &'a [crate::song::NativeStep],
        charts: BorrowedCachedCharts<'a>,
    }
}

bincode::wire_struct! {
    encode;
    struct BorrowedCachedSong<'a> {
        cache_version: u8,
        rssp_version: &'static str,
        mono_threshold: usize,
        directory_hash: u64,
        data: BorrowedCachedSongMeta<'a>,
        chart_payloads: &'a [CachedChartPayloadIndex],
    }
}

impl From<CachedChartDisplayBpm> for ChartDisplayBpm {
    fn from(c: CachedChartDisplayBpm) -> Self {
        match c {
            CachedChartDisplayBpm::Specified { min, max } => Self::Specified { min, max },
            CachedChartDisplayBpm::Random => Self::Random,
        }
    }
}

impl From<&ChartDisplayBpm> for CachedChartDisplayBpm {
    fn from(c: &ChartDisplayBpm) -> Self {
        match c {
            ChartDisplayBpm::Specified { min, max } => Self::Specified {
                min: *min,
                max: *max,
            },
            ChartDisplayBpm::Random => Self::Random,
        }
    }
}

#[must_use]
pub fn parse_chart_display_bpm(tag: Option<&str>) -> Option<CachedChartDisplayBpm> {
    let s = tag?.trim();
    if s.is_empty() {
        return None;
    }
    if s == "*" {
        return Some(CachedChartDisplayBpm::Random);
    }
    let (min, max) = if let Some((a, b)) = s.split_once(':') {
        (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?)
    } else {
        let v = s.parse::<f64>().ok()?;
        (v, v)
    };
    if min.is_finite() && max.is_finite() && min > 0.0 && max > 0.0 {
        Some(CachedChartDisplayBpm::Specified {
            min: min.min(max),
            max: min.max(max),
        })
    } else {
        None
    }
}

#[must_use]
pub fn build_chart_totals(
    parsed_notes: &[CachedParsedNote],
    timing: &TimingData,
) -> (i32, u32, u32, u32) {
    build_chart_totals_with_rows(parsed_notes, timing, |row| timing.get_beat_for_row(row))
}

fn build_chart_totals_with_rows(
    parsed_notes: &[CachedParsedNote],
    timing: &TimingData,
    beat_for_row: impl Fn(usize) -> Option<f32>,
) -> (i32, u32, u32, u32) {
    let mut holds_total = 0u32;
    let mut rolls_total = 0u32;
    let mut mines_total = 0u32;
    // Parsed charts are ordered by row. Count each scoring row directly and
    // share its timing checks across chords; retain a fallback for callers
    // supplying unordered cached/imported notes.
    let ordered = parsed_notes
        .windows(2)
        .all(|pair| pair[0].row_index <= pair[1].row_index);
    let mut rows = if ordered {
        Vec::new()
    } else {
        Vec::with_capacity(parsed_notes.len())
    };
    let mut row_count = 0usize;
    for group in parsed_notes.chunk_by(|a, b| a.row_index == b.row_index) {
        let row_index = group[0].row_index as usize;
        let Some(beat) = beat_for_row(row_index) else {
            continue;
        };
        if !timing.is_judgable_at_beat(beat) {
            continue;
        }
        let mut scoring_row = false;
        for parsed in group {
            match parsed.note_type {
                CachedNoteType::Hold => {
                    holds_total = holds_total.saturating_add(1);
                    scoring_row = true;
                }
                CachedNoteType::Roll => {
                    rolls_total = rolls_total.saturating_add(1);
                    scoring_row = true;
                }
                CachedNoteType::Mine => mines_total = mines_total.saturating_add(1),
                CachedNoteType::Tap | CachedNoteType::Lift => scoring_row = true,
                CachedNoteType::Fake => {}
            }
        }
        if scoring_row {
            if ordered {
                row_count += 1;
            } else {
                rows.push(row_index);
            }
        }
    }
    if !ordered {
        rows.sort_unstable();
        rows.dedup();
        row_count = rows.len();
    }
    let possible_i64 = i64::try_from(row_count).unwrap_or(i64::MAX) * 5
        + i64::from(holds_total) * i64::from(HOLD_SCORE_HELD)
        + i64::from(rolls_total) * i64::from(HOLD_SCORE_HELD);
    (
        possible_i64.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        holds_total,
        rolls_total,
        mines_total,
    )
}

#[inline(always)]
#[must_use]
pub fn chart_has_attacks(attacks: Option<&str>) -> bool {
    attacks.is_some_and(|attacks| !attacks.trim().is_empty())
}

#[must_use]
pub fn build_measure_seconds(timing: &TimingData, measure_count: usize) -> Vec<f32> {
    let mut seconds = Vec::with_capacity(measure_count);
    // Measures advance monotonically. Guard cursor compatibility for duplicate,
    // subrow, and invalid BPMs, and keep short lists on the direct path.
    if measure_count >= 16 && timing.supports_row_time_cache() {
        let mut cache = deadsync_rules::timing::BeatTimeCache::new(timing);
        for measure in 0..measure_count {
            let time_ns = timing.get_time_for_beat_ns_cached((measure as f32) * 4.0, &mut cache);
            seconds.push((time_ns as f64 * 1.0e-9) as f32);
        }
    } else {
        for measure in 0..measure_count {
            seconds.push(timing.get_time_for_beat((measure as f32) * 4.0));
        }
    }
    seconds
}

pub fn build_gameplay_chart_from_payload(
    chart: CachedChartPayload,
    global_offset_seconds: f32,
) -> GameplayChartData {
    let timing_segments: TimingSegments = chart.timing_segments.into();
    let row_to_beat = chart.row_to_beat;
    let timing = TimingData::from_segments(
        -chart.offset,
        global_offset_seconds,
        &timing_segments,
        &row_to_beat,
    );
    GameplayChartData {
        notes: chart.notes,
        parsed_notes: chart
            .parsed_notes
            .into_iter()
            .map(ParsedNote::from)
            .collect(),
        row_to_beat,
        timing_segments,
        timing,
        chart_attacks: chart.chart_attacks,
    }
}

/// Chart radar terms before division by the music length. Heads count toward
/// Stream and fixed eight-beat Voltage windows; holds add one extra head there.
/// Chaos counts occupied rows finer than an eighth note, including mine rows.
pub fn build_chart_radar_numerators(notes: &[CachedParsedNote], row_to_beat: &[f32]) -> [f32; 5] {
    let notes = if notes
        .windows(2)
        .all(|pair| pair[0].row_index <= pair[1].row_index)
    {
        std::borrow::Cow::Borrowed(notes)
    } else {
        let mut ordered = notes.to_vec();
        ordered.sort_by_key(|note| note.row_index);
        std::borrow::Cow::Owned(ordered)
    };
    let mut stream = 0u32;
    let mut holds = 0u32;
    let mut jumps = 0u32;
    let mut chaos = 0u32;
    let mut last_row = 0u64;
    let mut window = None;
    let mut window_notes = 0u32;
    let mut peak_notes = 0u32;
    let mut previous_row = None;
    for group in notes.chunk_by(|a, b| a.row_index == b.row_index) {
        let Some(&beat) = row_to_beat.get(group[0].row_index as usize) else {
            continue;
        };
        if !beat.is_finite() || beat < 0.0 {
            continue;
        }
        let row = (beat * 48.0).round() as u64;
        last_row = last_row.max(row);
        if window != Some(row / 384) {
            peak_notes = peak_notes.max(window_notes);
            window_notes = 0;
            window = Some(row / 384);
        }
        let mut taps = 0u32;
        for note in group {
            if note.note_type != CachedNoteType::Mine {
                taps = taps.saturating_add(1);
                stream = stream.saturating_add(1);
                window_notes = window_notes.saturating_add(1);
            }
            if note.note_type == CachedNoteType::Hold {
                holds = holds.saturating_add(1);
                stream = stream.saturating_add(1);
                window_notes = window_notes.saturating_add(1);
            }
            if matches!(note.note_type, CachedNoteType::Hold | CachedNoteType::Roll)
                && let Some(tail) = note
                    .tail_row_index
                    .and_then(|tail| row_to_beat.get(tail as usize))
                && tail.is_finite()
                && *tail >= 0.0
            {
                last_row = last_row.max((tail * 48.0).round() as u64);
            }
        }
        jumps = jumps.saturating_add(u32::from(taps >= 2));
        if previous_row != Some(row) && !row.is_multiple_of(24) {
            chaos = chaos.saturating_add(1);
        }
        previous_row = Some(row);
    }
    peak_notes = peak_notes.max(window_notes);
    [
        stream as f32 / 7.0,
        (peak_notes as f32 / 8.0) * (last_row as f32 / 48.0) / 10.0,
        jumps as f32,
        holds as f32,
        chaos as f32 * 0.5,
    ]
}

pub fn build_chart_meta(chart: SerializableChartData, global_offset_seconds: f32) -> ChartData {
    let computed = compute_cached_chart_meta(&chart, global_offset_seconds);
    build_chart_meta_with_computed(chart, computed)
}

fn build_chart_meta_with_computed(
    chart: SerializableChartData,
    computed: ComputedCachedChartMeta,
) -> ChartData {
    ChartData {
        chart_type: chart.chart_type,
        difficulty: chart.difficulty,
        description: chart.description,
        chart_name: chart.chart_name,
        meter: chart.meter,
        step_artist: chart.step_artist,
        music_file: chart.music_file,
        music_path: chart.music_path.map(PathBuf::from),
        short_hash: chart.short_hash,
        stats: chart.stats.into(),
        radar_numerators: computed.radar_numerators,
        tech_counts: chart.tech_counts.into(),
        mines_nonfake: chart.mines_nonfake,
        stamina_counts: chart.stamina_counts.into(),
        total_streams: chart.total_streams,
        matrix_rating: chart.matrix_rating,
        matrix_profile: chart.matrix_profile.into_iter().map(Into::into).collect(),
        max_nps: chart.max_nps,
        sn_detailed_breakdown: chart.sn_detailed_breakdown,
        sn_partial_breakdown: chart.sn_partial_breakdown,
        sn_simple_breakdown: chart.sn_simple_breakdown,
        detailed_breakdown: chart.detailed_breakdown,
        partial_breakdown: chart.partial_breakdown,
        simple_breakdown: chart.simple_breakdown,
        total_measures: chart.total_measures,
        measure_nps_vec: chart.measure_nps_vec,
        measure_seconds_vec: computed.measure_seconds_vec,
        first_second: computed.first_second,
        has_note_data: computed.has_note_data,
        has_chart_attacks: computed.has_chart_attacks,
        possible_grade_points: computed.possible_grade_points,
        holds_total: computed.holds_total,
        rolls_total: computed.rolls_total,
        mines_total: computed.mines_total,
        display_bpm: chart.display_bpm.map(Into::into),
        min_bpm: chart.min_bpm,
        max_bpm: chart.max_bpm,
    }
}

#[must_use]
pub fn build_cached_chart_meta(
    chart: &SerializableChartData,
    global_offset_seconds: f32,
) -> CachedChartMeta {
    let computed = compute_cached_chart_meta(chart, global_offset_seconds);
    CachedChartMeta {
        chart_type: chart.chart_type.clone(),
        difficulty: chart.difficulty.clone(),
        description: chart.description.clone(),
        chart_name: chart.chart_name.clone(),
        meter: chart.meter,
        step_artist: chart.step_artist.clone(),
        music_file: chart.music_file.clone(),
        music_path: chart.music_path.clone(),
        short_hash: chart.short_hash.clone(),
        stats: chart.stats.clone(),
        radar_numerators: computed.radar_numerators,
        tech_counts: chart.tech_counts,
        mines_nonfake: chart.mines_nonfake,
        stamina_counts: chart.stamina_counts,
        total_streams: chart.total_streams,
        matrix_rating: chart.matrix_rating,
        matrix_profile: chart.matrix_profile.clone(),
        max_nps: chart.max_nps,
        sn_detailed_breakdown: chart.sn_detailed_breakdown.clone(),
        sn_partial_breakdown: chart.sn_partial_breakdown.clone(),
        sn_simple_breakdown: chart.sn_simple_breakdown.clone(),
        detailed_breakdown: chart.detailed_breakdown.clone(),
        partial_breakdown: chart.partial_breakdown.clone(),
        simple_breakdown: chart.simple_breakdown.clone(),
        total_measures: chart.total_measures,
        measure_nps_vec: chart.measure_nps_vec.clone(),
        measure_seconds_vec: computed.measure_seconds_vec,
        first_second: computed.first_second,
        has_note_data: computed.has_note_data,
        has_chart_attacks: computed.has_chart_attacks,
        possible_grade_points: computed.possible_grade_points,
        holds_total: computed.holds_total,
        rolls_total: computed.rolls_total,
        mines_total: computed.mines_total,
        display_bpm: chart.display_bpm.clone(),
        min_bpm: chart.min_bpm,
        max_bpm: chart.max_bpm,
    }
}

struct ComputedCachedChartMeta {
    radar_numerators: [f32; 5],
    measure_seconds_vec: Vec<f32>,
    first_second: f32,
    has_note_data: bool,
    has_chart_attacks: bool,
    possible_grade_points: i32,
    holds_total: u32,
    rolls_total: u32,
    mines_total: u32,
}

fn build_meta_timing(chart: &SerializableChartData, global_offset_seconds: f32) -> TimingData {
    // Metadata needs elapsed time and judgability, not visual speed/scroll
    // caches or signature/tick/combo tables. Retain fakes for chart totals.
    let mut timing_segments = chart.timing_segments.elapsed_time_segments();
    timing_segments.fakes = chart
        .timing_segments
        .fakes
        .iter()
        .map(|&(beat, length)| FakeSegment { beat, length })
        .collect();
    // Keep the row table borrowed for totals instead of cloning it into timing.
    TimingData::from_segments(-chart.offset, global_offset_seconds, &timing_segments, &[])
}

fn reuse_or_build_meta_timing<'a>(
    charts: &[SerializableChartData],
    index: usize,
    global_offset_seconds: f32,
    cached: &'a mut Option<(usize, TimingData)>,
) -> &'a TimingData {
    let chart = &charts[index];
    let reuse = cached.as_ref().is_some_and(|(prev_ix, _)| {
        let prev = &charts[*prev_ix];
        prev.offset.to_bits() == chart.offset.to_bits()
            && prev.timing_segments.meta_segments_eq(&chart.timing_segments)
    });
    if !reuse {
        *cached = Some((index, build_meta_timing(chart, global_offset_seconds)));
    }
    &cached.as_ref().unwrap().1
}

fn compute_cached_chart_meta(
    chart: &SerializableChartData,
    global_offset_seconds: f32,
) -> ComputedCachedChartMeta {
    let timing = build_meta_timing(chart, global_offset_seconds);
    compute_cached_chart_meta_with_timing(chart, &timing)
}

fn compute_cached_chart_meta_with_timing(
    chart: &SerializableChartData,
    timing: &TimingData,
) -> ComputedCachedChartMeta {
    let radar_numerators = build_chart_radar_numerators(&chart.parsed_notes, &chart.row_to_beat);
    let (possible_grade_points, holds_total, rolls_total, mines_total) =
        build_chart_totals_with_rows(&chart.parsed_notes, timing, |row| {
            chart.row_to_beat.get(row).copied()
        });
    let first_second = 0.0_f32.min(timing.get_time_for_beat(0.0));
    let measure_seconds_vec = build_measure_seconds(timing, chart.measure_nps_vec.len());
    ComputedCachedChartMeta {
        radar_numerators,
        measure_seconds_vec,
        first_second,
        has_note_data: !chart.notes.is_empty(),
        has_chart_attacks: chart_has_attacks(chart.chart_attacks.as_deref()),
        possible_grade_points,
        holds_total,
        rolls_total,
        mines_total,
    }
}

fn compute_all_chart_metas(
    charts: &[SerializableChartData],
    global_offset_seconds: f32,
) -> Vec<ComputedCachedChartMeta> {
    let mut cached_timing: Option<(usize, TimingData)> = None;
    let mut out = Vec::with_capacity(charts.len());
    for index in 0..charts.len() {
        let timing =
            reuse_or_build_meta_timing(charts, index, global_offset_seconds, &mut cached_timing);
        out.push(compute_cached_chart_meta_with_timing(&charts[index], timing));
    }
    out
}

impl<'a> BorrowedCachedChartMeta<'a> {
    fn from_computed(chart: &'a SerializableChartData, computed: &'a ComputedCachedChartMeta) -> Self {
        Self {
            chart_type: &chart.chart_type,
            difficulty: &chart.difficulty,
            description: &chart.description,
            chart_name: &chart.chart_name,
            meter: chart.meter,
            step_artist: &chart.step_artist,
            music_file: &chart.music_file,
            music_path: chart.music_path.as_deref(),
            short_hash: &chart.short_hash,
            stats: &chart.stats,
            radar_numerators: computed.radar_numerators,
            tech_counts: chart.tech_counts,
            mines_nonfake: chart.mines_nonfake,
            stamina_counts: chart.stamina_counts,
            total_streams: chart.total_streams,
            matrix_rating: chart.matrix_rating,
            matrix_profile: &chart.matrix_profile,
            max_nps: chart.max_nps,
            sn_detailed_breakdown: &chart.sn_detailed_breakdown,
            sn_partial_breakdown: &chart.sn_partial_breakdown,
            sn_simple_breakdown: &chart.sn_simple_breakdown,
            detailed_breakdown: &chart.detailed_breakdown,
            partial_breakdown: &chart.partial_breakdown,
            simple_breakdown: &chart.simple_breakdown,
            total_measures: chart.total_measures,
            measure_nps_vec: &chart.measure_nps_vec,
            measure_seconds_vec: &computed.measure_seconds_vec,
            first_second: computed.first_second,
            has_note_data: computed.has_note_data,
            has_chart_attacks: computed.has_chart_attacks,
            possible_grade_points: computed.possible_grade_points,
            holds_total: computed.holds_total,
            rolls_total: computed.rolls_total,
            mines_total: computed.mines_total,
            display_bpm: chart.display_bpm.as_ref(),
            min_bpm: chart.min_bpm,
            max_bpm: chart.max_bpm,
        }
    }
}

pub fn build_chart_meta_from_cache(chart: CachedChartMeta) -> ChartData {
    ChartData {
        chart_type: chart.chart_type,
        difficulty: chart.difficulty,
        description: chart.description,
        chart_name: chart.chart_name,
        meter: chart.meter,
        step_artist: chart.step_artist,
        music_file: chart.music_file,
        music_path: chart.music_path.map(PathBuf::from),
        short_hash: chart.short_hash,
        stats: chart.stats.into(),
        radar_numerators: chart.radar_numerators,
        tech_counts: chart.tech_counts.into(),
        mines_nonfake: chart.mines_nonfake,
        stamina_counts: chart.stamina_counts.into(),
        total_streams: chart.total_streams,
        matrix_rating: chart.matrix_rating,
        matrix_profile: chart.matrix_profile.into_iter().map(Into::into).collect(),
        max_nps: chart.max_nps,
        sn_detailed_breakdown: chart.sn_detailed_breakdown,
        sn_partial_breakdown: chart.sn_partial_breakdown,
        sn_simple_breakdown: chart.sn_simple_breakdown,
        detailed_breakdown: chart.detailed_breakdown,
        partial_breakdown: chart.partial_breakdown,
        simple_breakdown: chart.simple_breakdown,
        total_measures: chart.total_measures,
        measure_nps_vec: chart.measure_nps_vec,
        measure_seconds_vec: chart.measure_seconds_vec,
        first_second: chart.first_second,
        has_note_data: chart.has_note_data,
        has_chart_attacks: chart.has_chart_attacks,
        possible_grade_points: chart.possible_grade_points,
        holds_total: chart.holds_total,
        rolls_total: chart.rolls_total,
        mines_total: chart.mines_total,
        display_bpm: chart.display_bpm.map(Into::into),
        min_bpm: chart.min_bpm,
        max_bpm: chart.max_bpm,
    }
}

fn build_gameplay_chart_from_ref(
    chart: &SerializableChartData,
    global_offset_seconds: f32,
) -> GameplayChartData {
    let timing_segments: TimingSegments = chart.timing_segments.clone().into();
    let timing = TimingData::from_segments(
        -chart.offset,
        global_offset_seconds,
        &timing_segments,
        &chart.row_to_beat,
    );
    GameplayChartData {
        notes: chart.notes.clone(),
        parsed_notes: chart
            .parsed_notes
            .iter()
            .cloned()
            .map(ParsedNote::from)
            .collect(),
        row_to_beat: chart.row_to_beat.clone(),
        timing_segments,
        timing,
        chart_attacks: chart.chart_attacks.clone(),
    }
}

pub fn build_requested_gameplay_charts(
    song: &SerializableSongData,
    requested_chart_ixs: &[usize],
    global_offset_seconds: f32,
) -> Result<Vec<GameplayChartData>, String> {
    requested_chart_ixs
        .iter()
        .map(|&chart_ix| {
            let chart = song
                .charts
                .get(chart_ix)
                .ok_or_else(|| format!("Chart index {chart_ix} out of range"))?;
            Ok(build_gameplay_chart_from_ref(chart, global_offset_seconds))
        })
        .collect()
}

// Cache writing has already finished when the parse fallback reaches here.
// Move each unique chart's buffers; duplicate requests still own independent data.
fn take_requested_gameplay_charts(
    song: &mut SerializableSongData,
    requested_chart_ixs: &[usize],
    global_offset_seconds: f32,
) -> Result<Vec<GameplayChartData>, String> {
    if let Some(&chart_ix) = requested_chart_ixs
        .iter()
        .find(|&&ix| ix >= song.charts.len())
    {
        return Err(format!("Chart index {chart_ix} out of range"));
    }
    Ok(
        collect_requested_cached_charts(requested_chart_ixs, |chart_ix| {
            let chart = &mut song.charts[chart_ix];
            Some(build_gameplay_chart_from_payload(
                CachedChartPayload {
                    offset: chart.offset,
                    notes: std::mem::take(&mut chart.notes),
                    parsed_notes: std::mem::take(&mut chart.parsed_notes),
                    row_to_beat: std::mem::take(&mut chart.row_to_beat),
                    timing_segments: std::mem::take(&mut chart.timing_segments),
                    chart_attacks: chart.chart_attacks.take(),
                },
                global_offset_seconds,
            ))
        })
        .expect("requested chart indices were validated"),
    )
}

pub fn build_song_meta(song: SerializableSongData, global_offset_seconds: f32) -> SongData {
    let computed = compute_all_chart_metas(&song.charts, global_offset_seconds);
    build_song_meta_with_computed(song, computed)
}

fn build_song_meta_with_computed(
    song: SerializableSongData,
    computed: Vec<ComputedCachedChartMeta>,
) -> SongData {
    SongData {
        simfile_path: PathBuf::from(song.simfile_path),
        title: song.title,
        subtitle: song.subtitle,
        translit_title: song.translit_title,
        translit_subtitle: song.translit_subtitle,
        artist: song.artist,
        translit_artist: song.translit_artist,
        genre: song.genre,
        banner_path: song.banner_path.map(PathBuf::from),
        background_path: song.background_path.map(PathBuf::from),
        background_changes: song
            .background_changes
            .into_iter()
            .map(SongBackgroundChange::from)
            .collect(),
        background_layer2_changes: song
            .background_layer2_changes
            .into_iter()
            .map(SongBackgroundChange::from)
            .collect(),
        foreground_changes: song
            .foreground_changes
            .into_iter()
            .map(SongForegroundChange::from)
            .collect(),
        background_lua_changes: song
            .background_lua_changes
            .into_iter()
            .map(SongBackgroundLuaChange::from)
            .collect(),
        foreground_lua_changes: song
            .foreground_lua_changes
            .into_iter()
            .map(SongForegroundLuaChange::from)
            .collect(),
        has_lua: song.has_lua,
        cdtitle_path: song.cdtitle_path.map(PathBuf::from),
        music_path: song.music_path.map(PathBuf::from),
        display_bpm: song.display_bpm,
        offset: song.offset,
        sample_start: song.sample_start,
        sample_length: song.sample_length,
        min_bpm: song.min_bpm,
        max_bpm: song.max_bpm,
        normalized_bpms: song.normalized_bpms,
        song_timing: song
            .song_timing
            .map(|segments| TimingData::from_segments(-song.offset, 0.0, &segments.into(), &[])),
        music_length_seconds: song.music_length_seconds,
        first_second: song.first_second,
        total_length_seconds: song.total_length_seconds,
        precise_last_second_seconds: song.precise_last_second_seconds,
        precise_note_first_second_seconds: song.precise_note_first_second_seconds,
        precise_note_last_second_seconds: song.precise_note_last_second_seconds,
        last_second_hint: song.last_second_hint,
        charts: song
            .charts
            .into_iter()
            .zip(computed)
            .map(|(chart, meta)| build_chart_meta_with_computed(chart, meta))
            .collect(),
    }
}

#[must_use]
pub fn build_cached_song_meta(
    song: &SerializableSongData,
    global_offset_seconds: f32,
) -> CachedSongMeta {
    CachedSongMeta {
        simfile_path: song.simfile_path.clone(),
        title: song.title.clone(),
        subtitle: song.subtitle.clone(),
        translit_title: song.translit_title.clone(),
        translit_subtitle: song.translit_subtitle.clone(),
        artist: song.artist.clone(),
        translit_artist: song.translit_artist.clone(),
        genre: song.genre.clone(),
        banner_path: song.banner_path.clone(),
        background_path: song.background_path.clone(),
        background_changes: song.background_changes.clone(),
        background_layer2_changes: song.background_layer2_changes.clone(),
        foreground_changes: song.foreground_changes.clone(),
        background_lua_changes: song.background_lua_changes.clone(),
        foreground_lua_changes: song.foreground_lua_changes.clone(),
        has_lua: song.has_lua,
        cdtitle_path: song.cdtitle_path.clone(),
        music_path: song.music_path.clone(),
        display_bpm: song.display_bpm.clone(),
        offset: song.offset,
        sample_start: song.sample_start,
        sample_length: song.sample_length,
        min_bpm: song.min_bpm,
        max_bpm: song.max_bpm,
        normalized_bpms: song.normalized_bpms.clone(),
        song_timing: song.song_timing.clone(),
        music_length_seconds: song.music_length_seconds,
        first_second: song.first_second,
        total_length_seconds: song.total_length_seconds,
        precise_last_second_seconds: song.precise_last_second_seconds,
        precise_note_first_second_seconds: song.precise_note_first_second_seconds,
        precise_note_last_second_seconds: song.precise_note_last_second_seconds,
        last_second_hint: song.last_second_hint,
        native_steps: song.native_steps.clone(),
        charts: song
            .charts
            .iter()
            .map(|chart| build_cached_chart_meta(chart, global_offset_seconds))
            .collect(),
    }
}

impl<'a> BorrowedCachedSongMeta<'a> {
    fn new(song: &'a SerializableSongData, charts: BorrowedCachedCharts<'a>) -> Self {
        Self {
            simfile_path: &song.simfile_path,
            title: &song.title,
            subtitle: &song.subtitle,
            translit_title: &song.translit_title,
            translit_subtitle: &song.translit_subtitle,
            artist: &song.artist,
            translit_artist: &song.translit_artist,
            genre: &song.genre,
            banner_path: song.banner_path.as_deref(),
            background_path: song.background_path.as_deref(),
            background_changes: &song.background_changes,
            background_layer2_changes: &song.background_layer2_changes,
            foreground_changes: &song.foreground_changes,
            background_lua_changes: &song.background_lua_changes,
            foreground_lua_changes: &song.foreground_lua_changes,
            has_lua: song.has_lua,
            cdtitle_path: song.cdtitle_path.as_deref(),
            music_path: song.music_path.as_deref(),
            display_bpm: &song.display_bpm,
            offset: song.offset,
            sample_start: song.sample_start,
            sample_length: song.sample_length,
            min_bpm: song.min_bpm,
            max_bpm: song.max_bpm,
            normalized_bpms: &song.normalized_bpms,
            song_timing: song.song_timing.as_ref(),
            music_length_seconds: song.music_length_seconds,
            first_second: song.first_second,
            total_length_seconds: song.total_length_seconds,
            precise_last_second_seconds: song.precise_last_second_seconds,
            precise_note_first_second_seconds: song.precise_note_first_second_seconds,
            precise_note_last_second_seconds: song.precise_note_last_second_seconds,
            last_second_hint: song.last_second_hint,
            native_steps: &song.native_steps,
            charts,
        }
    }
}

pub fn build_song_meta_from_cache(song: CachedSongMeta) -> SongData {
    SongData {
        simfile_path: PathBuf::from(song.simfile_path),
        title: song.title,
        subtitle: song.subtitle,
        translit_title: song.translit_title,
        translit_subtitle: song.translit_subtitle,
        artist: song.artist,
        translit_artist: song.translit_artist,
        genre: song.genre,
        banner_path: song.banner_path.map(PathBuf::from),
        background_path: song.background_path.map(PathBuf::from),
        background_changes: song
            .background_changes
            .into_iter()
            .map(SongBackgroundChange::from)
            .collect(),
        background_layer2_changes: song
            .background_layer2_changes
            .into_iter()
            .map(SongBackgroundChange::from)
            .collect(),
        foreground_changes: song
            .foreground_changes
            .into_iter()
            .map(SongForegroundChange::from)
            .collect(),
        background_lua_changes: song
            .background_lua_changes
            .into_iter()
            .map(SongBackgroundLuaChange::from)
            .collect(),
        foreground_lua_changes: song
            .foreground_lua_changes
            .into_iter()
            .map(SongForegroundLuaChange::from)
            .collect(),
        has_lua: song.has_lua,
        cdtitle_path: song.cdtitle_path.map(PathBuf::from),
        music_path: song.music_path.map(PathBuf::from),
        display_bpm: song.display_bpm,
        offset: song.offset,
        sample_start: song.sample_start,
        sample_length: song.sample_length,
        min_bpm: song.min_bpm,
        max_bpm: song.max_bpm,
        normalized_bpms: song.normalized_bpms,
        song_timing: song
            .song_timing
            .map(|segments| TimingData::from_segments(-song.offset, 0.0, &segments.into(), &[])),
        music_length_seconds: song.music_length_seconds,
        first_second: song.first_second,
        total_length_seconds: song.total_length_seconds,
        precise_last_second_seconds: song.precise_last_second_seconds,
        precise_note_first_second_seconds: song.precise_note_first_second_seconds,
        precise_note_last_second_seconds: song.precise_note_last_second_seconds,
        last_second_hint: song.last_second_hint,
        charts: song
            .charts
            .into_iter()
            .map(build_chart_meta_from_cache)
            .collect(),
    }
}

pub fn song_cache_path(cache_dir: &Path, simfile_path: &Path) -> Result<PathBuf, std::io::Error> {
    let canonical_path = simfile_path.canonicalize()?;
    Ok(cache_hash_path(cache_dir, path_hash(&canonical_path)))
}

fn cache_hash_path(cache_dir: &Path, hash: u64) -> PathBuf {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut file_name = [0u8; 20];
    for (index, digit) in file_name[..16].iter_mut().enumerate() {
        *digit = HEX[((hash >> ((15 - index) * 4)) & 0xf) as usize];
    }
    file_name[16..].copy_from_slice(b".bin");
    // The lookup table and suffix contain only valid ASCII.
    let file_name =
        std::str::from_utf8(&file_name).expect("cache hash filename is always valid ASCII");
    let mut path = PathBuf::with_capacity(cache_dir.as_os_str().len() + file_name.len() + 4);
    path.push(cache_dir);
    path.push(&file_name[..2]);
    path.push(file_name);
    path
}

#[must_use]
pub fn load_song_cache_file(
    path: &Path,
    cache_path: &Path,
    verify_freshness: bool,
) -> Option<SongData> {
    let mut entries = FolderEntries::default();
    let mut folder = SongFolder::new(path, verify_freshness, &mut entries);
    load_song_cache_file_in(&mut folder, cache_path, verify_freshness, &mut Vec::new())
}

fn load_song_cache_file_in(
    folder: &mut SongFolder<'_>,
    cache_path: &Path,
    verify_freshness: bool,
    header: &mut Vec<u8>,
) -> Option<SongData> {
    let cached_song = load_cached_song_in(folder, cache_path, verify_freshness, header)?;
    Some(build_song_meta_from_cache(cached_song.data))
}

struct VecAppendWriter<'a>(&'a mut Vec<u8>);

impl bincode::enc::write::Writer for VecAppendWriter<'_> {
    #[inline(always)]
    fn write(&mut self, bytes: &[u8]) -> Result<(), bincode::error::EncodeError> {
        self.0.extend_from_slice(bytes);
        Ok(())
    }
}

fn encode_chart_payloads_reused(
    data: &SerializableSongData,
    payload_bytes: &mut Vec<u8>,
    chart_payloads: &mut Vec<CachedChartPayloadIndex>,
) -> Result<(), bincode::error::EncodeError> {
    payload_bytes.clear();
    if payload_bytes.capacity() == 0 && !data.charts.is_empty() {
        let est: usize = data
            .charts
            .iter()
            .map(|c| c.notes.len() + c.parsed_notes.len() * 8 + c.row_to_beat.len() * 4 + 64)
            .sum();
        payload_bytes.reserve(est);
    }
    chart_payloads.clear();
    chart_payloads.reserve(data.charts.len());
    let config = bincode::config::standard();
    for chart in &data.charts {
        let offset = payload_bytes.len() as u64;
        let payload = BorrowedCachedChartPayload::from(chart);
        let mut encoder = bincode::enc::EncoderImpl::new(VecAppendWriter(payload_bytes), config);
        payload.encode(&mut encoder)?;
        let len = payload_bytes.len() as u64 - offset;
        chart_payloads.push(CachedChartPayloadIndex { offset, len });
    }
    Ok(())
}

pub fn write_song_cache_file(
    cache_path: &Path,
    data: &SerializableSongData,
    global_offset_seconds: f32,
) -> Result<(), SongCacheWriteError> {
    let mut encoded_header = Vec::new();
    let mut payload_scratch = Vec::new();
    let mut chart_payloads = Vec::new();
    write_song_cache_file_in(
        cache_path,
        data,
        BorrowedCachedCharts::Compute {
            charts: &data.charts,
            global_offset_seconds,
        },
        None,
        &mut encoded_header,
        &mut payload_scratch,
        &mut chart_payloads,
    )
}

fn write_song_cache_file_in(
    cache_path: &Path,
    data: &SerializableSongData,
    charts: BorrowedCachedCharts<'_>,
    precomputed_dir_hash: Option<u64>,
    encoded_header: &mut Vec<u8>,
    payload_scratch: &mut Vec<u8>,
    chart_payloads: &mut Vec<CachedChartPayloadIndex>,
) -> Result<(), SongCacheWriteError> {
    let directory_hash = match precomputed_dir_hash {
        Some(hash) => hash,
        None => get_song_directory_hash(Path::new(&data.simfile_path))
            .map_err(SongCacheWriteError::DirectoryHash)?,
    };
    encode_chart_payloads_reused(data, payload_scratch, chart_payloads)
        .map_err(|_| SongCacheWriteError::EncodePayload)?;
    encode_song_cache_header_with_prefix(
        data,
        charts,
        directory_hash,
        chart_payloads,
        encoded_header,
    )
    .map_err(|_| SongCacheWriteError::EncodeHeader)?;
    if let Some(parent) = cache_path.parent() {
        fs::create_dir_all(parent).map_err(|source| SongCacheWriteError::CreateDir {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let mut file = fs::File::create(cache_path).map_err(SongCacheWriteError::CreateFile)?;
    file.write_all(encoded_header)
        .map_err(SongCacheWriteError::Write)?;
    if !payload_scratch.is_empty() {
        file.write_all(payload_scratch)
            .map_err(SongCacheWriteError::Write)?;
    }
    Ok(())
}

fn encode_song_cache_header_with_prefix(
    data: &SerializableSongData,
    charts: BorrowedCachedCharts<'_>,
    directory_hash: u64,
    chart_payloads: &[CachedChartPayloadIndex],
    encoded_header: &mut Vec<u8>,
) -> Result<(), bincode::error::EncodeError> {
    encoded_header.clear();
    if encoded_header.capacity() == 0 {
        encoded_header.reserve(SONG_CACHE_PREFIX_BYTES + 1024 + data.charts.len() * 512);
    }
    encoded_header.extend_from_slice(&SONG_CACHE_MAGIC);
    encoded_header.extend_from_slice(&[0u8; 8]);
    let cached_song = BorrowedCachedSong {
        cache_version: SONG_CACHE_VERSION,
        rssp_version: rssp::RSSP_VERSION,
        mono_threshold: SONG_ANALYSIS_MONO_THRESHOLD,
        directory_hash,
        data: BorrowedCachedSongMeta::new(data, charts),
        chart_payloads,
    };
    let mut encoder = bincode::enc::EncoderImpl::new(
        VecAppendWriter(encoded_header),
        bincode::config::standard(),
    );
    cached_song.encode(&mut encoder)?;
    let header_len = (encoded_header.len() - SONG_CACHE_PREFIX_BYTES) as u64;
    encoded_header[8..16].copy_from_slice(&header_len.to_le_bytes());
    Ok(())
}

#[must_use]
pub fn load_gameplay_charts_cache_file(
    song: &SongData,
    cache_path: &Path,
    requested_chart_ixs: &[usize],
    global_offset_seconds: f32,
    verify_freshness: bool,
) -> Option<Vec<GameplayChartData>> {
    let (cached_song, payload_start, mut file, mut buffer) =
        load_cached_song_for_gameplay(&song.simfile_path, cache_path, verify_freshness)?;
    collect_requested_cached_charts(requested_chart_ixs, |chart_ix| {
        let entry = *cached_song.chart_payloads.get(chart_ix)?;
        let payload = read_cached_chart_payload(&mut file, &mut buffer, payload_start, entry)?;
        Some(build_gameplay_chart_from_payload(
            payload,
            global_offset_seconds,
        ))
    })
}

fn collect_requested_cached_charts(
    requested_chart_ixs: &[usize],
    mut load_chart: impl FnMut(usize) -> Option<GameplayChartData>,
) -> Option<Vec<GameplayChartData>> {
    let mut charts = Vec::<GameplayChartData>::with_capacity(requested_chart_ixs.len());
    for (request_position, &chart_ix) in requested_chart_ixs.iter().enumerate() {
        if let Some(loaded_position) = requested_chart_ixs[..request_position]
            .iter()
            .position(|&loaded_ix| loaded_ix == chart_ix)
        {
            charts.push(charts.get(loaded_position)?.clone());
            continue;
        }
        let chart = load_chart(chart_ix)?;
        charts.push(chart);
    }
    Some(charts)
}

pub struct GameplayChartLoadOptions<'a> {
    pub cache_dir: &'a Path,
    pub parse_options: &'a ParseSongOptions,
    pub allow_cache_read: bool,
    pub allow_cache_write: bool,
    pub verify_cache_freshness: bool,
    pub global_offset_seconds: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameplayChartLoadSource {
    Cache { verify_freshness: bool },
    Parse,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GameplayChartLoadWarning {
    CachePath { path: PathBuf, error: String },
    CacheWrite { simfile_name: String, error: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct GameplaySongDataLoadReport {
    pub parse_ms: f64,
    pub write_ms: f64,
    pub elapsed_ms: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GameplayChartLoadReport {
    pub source: GameplayChartLoadSource,
    pub requested_count: usize,
    pub load_ms: f64,
    pub materialize_ms: f64,
    pub elapsed_ms: f64,
    pub song_data_load: Option<GameplaySongDataLoadReport>,
    pub warnings: Vec<GameplayChartLoadWarning>,
}

pub struct GameplayChartLoadResult {
    pub charts: Vec<GameplayChartData>,
    pub report: GameplayChartLoadReport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameplayChartLoadLogLevel {
    Debug,
    Info,
    Warn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayChartLoadLogEntry {
    pub level: GameplayChartLoadLogLevel,
    pub message: String,
}

impl GameplayChartLoadLogEntry {
    pub fn debug(message: impl Into<String>) -> Self {
        Self {
            level: GameplayChartLoadLogLevel::Debug,
            message: message.into(),
        }
    }

    pub fn info(message: impl Into<String>) -> Self {
        Self {
            level: GameplayChartLoadLogLevel::Info,
            message: message.into(),
        }
    }

    pub fn warn(message: impl Into<String>) -> Self {
        Self {
            level: GameplayChartLoadLogLevel::Warn,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeSongLoadLogLevel {
    Debug,
    Warn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeSongLoadLogEntry {
    pub level: RuntimeSongLoadLogLevel,
    pub message: String,
}

impl RuntimeSongLoadLogEntry {
    pub fn debug(message: impl Into<String>) -> Self {
        Self {
            level: RuntimeSongLoadLogLevel::Debug,
            message: message.into(),
        }
    }

    pub fn warn(message: impl Into<String>) -> Self {
        Self {
            level: RuntimeSongLoadLogLevel::Warn,
            message: message.into(),
        }
    }
}

pub struct RuntimeSongLoadOptions<'a> {
    pub cache_dir: &'a Path,
    pub parse_options: &'a ParseSongOptions,
    pub fastload: bool,
    pub cachesongs: bool,
    pub verify_cache_freshness: bool,
    pub global_offset_seconds: f32,
    pub capture_debug_logs: bool,
}

pub struct RuntimeSongLoadResult {
    pub song: SongData,
    pub cache_hit: bool,
    pub log_entries: Vec<RuntimeSongLoadLogEntry>,
}

pub fn load_song_with_cache_options<F>(
    simfile_path: &Path,
    options: &RuntimeSongLoadOptions<'_>,
    music_len: F,
) -> Result<RuntimeSongLoadResult, String>
where
    F: FnOnce(Option<&Path>) -> f32,
{
    let analyzer = SongAnalyzer::new(options.parse_options);
    let mut scratch = SongParseScratch::default();
    load_song_with_cache_options_in(simfile_path, options, &analyzer, &mut scratch, music_len)
}

pub fn load_song_with_cache_options_in<F>(
    simfile_path: &Path,
    options: &RuntimeSongLoadOptions<'_>,
    analyzer: &SongAnalyzer,
    scratch: &mut SongParseScratch,
    music_len: F,
) -> Result<RuntimeSongLoadResult, String>
where
    F: FnOnce(Option<&Path>) -> f32,
{
    let mut log_entries = if options.capture_debug_logs {
        Vec::with_capacity(3)
    } else {
        Vec::new()
    };
    let (entries, cache_header) = scratch.cache_read_buffers();
    let mut folder = SongFolder::new(simfile_path, options.verify_cache_freshness, entries);
    let cache_path = if options.fastload || options.cachesongs {
        runtime_song_cache_path(options.cache_dir, &mut folder, analyzer, &mut log_entries)
    } else {
        None
    };

    if (options.fastload || options.cachesongs)
        && let Some(cache_path) = cache_path.as_deref()
        && let Some(song) = load_song_cache_file_in(
            &mut folder,
            cache_path,
            options.verify_cache_freshness,
            cache_header,
        )
    {
        if options.capture_debug_logs {
            log_entries.push(RuntimeSongLoadLogEntry::debug(format!(
                "Cache hit for: {:?}",
                simfile_path.file_name().unwrap_or_default()
            )));
        }
        return Ok(RuntimeSongLoadResult {
            song,
            cache_hit: true,
            log_entries,
        });
    }
    // Finish listing once so the folder handle is closed before parsing while
    // reusing its entries and freshness hash for media resolution and caching.
    if options.cachesongs && cache_path.is_some() && !folder.was_opened() {
        folder.enable_freshness();
    }
    folder.finish_listing();
    let precomputed_dir_hash = if options.cachesongs && cache_path.is_some() {
        folder.directory_hash()
    } else {
        None
    };
    let has_folder_snapshot = folder.has_complete_snapshot();
    drop(folder);

    if options.capture_debug_logs {
        log_entries.push(runtime_song_parse_log_entry(simfile_path, options.fastload));
    }
    let song_data = parse_song_file_in_with_dir(
        simfile_path,
        options.parse_options,
        analyzer,
        scratch,
        has_folder_snapshot,
        music_len,
    )?;
    let computed_charts = compute_all_chart_metas(&song_data.charts, options.global_offset_seconds);
    if options.cachesongs
        && let Some(cache_path) = cache_path.as_deref()
        && let (cache_header, cache_payloads, cache_payload_indices) = scratch.cache_write_buffers()
        && let Err(error) = write_song_cache_file_in(
            cache_path,
            &song_data,
            BorrowedCachedCharts::Precomputed {
                charts: &song_data.charts,
                computed: &computed_charts,
            },
            precomputed_dir_hash,
            cache_header,
            cache_payloads,
            cache_payload_indices,
        )
    {
        log_entries.push(RuntimeSongLoadLogEntry::warn(format!(
            "Could not write song cache for {:?}: {error}",
            Path::new(&song_data.simfile_path)
                .file_name()
                .unwrap_or_default()
        )));
    }

    Ok(RuntimeSongLoadResult {
        song: build_song_meta_with_computed(song_data, computed_charts),
        cache_hit: false,
        log_entries,
    })
}

fn runtime_song_cache_path(
    cache_dir: &Path,
    folder: &mut SongFolder<'_>,
    analyzer: &SongAnalyzer,
    log_entries: &mut Vec<RuntimeSongLoadLogEntry>,
) -> Option<PathBuf> {
    match folder.canonical_simfile(analyzer.packs()) {
        Ok(path) => Some(cache_hash_path(cache_dir, path_hash(path))),
        Err(error) => {
            log_entries.push(RuntimeSongLoadLogEntry::warn(format!(
                "Could not generate cache path for {:?}: {error}. Caching disabled for this file.",
                folder.simfile()
            )));
            None
        }
    }
}

fn runtime_song_parse_log_entry(simfile_path: &Path, fastload: bool) -> RuntimeSongLoadLogEntry {
    let file_name = simfile_path.file_name().unwrap_or_default();
    if fastload {
        RuntimeSongLoadLogEntry::debug(format!("Cache miss for: {file_name:?}"))
    } else {
        RuntimeSongLoadLogEntry::debug(format!("Parsing (fastload disabled): {file_name:?}"))
    }
}

pub fn gameplay_chart_load_log_entries(
    song: &SongData,
    report: &GameplayChartLoadReport,
) -> Vec<GameplayChartLoadLogEntry> {
    let mut entries = Vec::with_capacity(report.warnings.len() + 3);
    entries.extend(
        report
            .warnings
            .iter()
            .map(gameplay_chart_load_warning_log_entry),
    );
    if let GameplayChartLoadSource::Cache { verify_freshness } = report.source {
        entries.push(gameplay_chart_cache_hit_log_entry(song, verify_freshness));
    }
    if let Some(song_data_load) = &report.song_data_load {
        entries.push(gameplay_song_data_load_log_entry(song, song_data_load));
    }
    entries.push(gameplay_chart_payload_load_log_entry(song, report));
    entries
}

fn gameplay_chart_load_warning_log_entry(
    warning: &GameplayChartLoadWarning,
) -> GameplayChartLoadLogEntry {
    match warning {
        GameplayChartLoadWarning::CachePath { path, error } => {
            GameplayChartLoadLogEntry::warn(format!(
                "Could not generate cache path for {path:?}: {error}. Caching disabled for this file."
            ))
        }
        GameplayChartLoadWarning::CacheWrite {
            simfile_name,
            error,
        } => GameplayChartLoadLogEntry::warn(format!(
            "Could not write song cache for {simfile_name:?}: {error}"
        )),
    }
}

fn gameplay_chart_cache_hit_log_entry(
    song: &SongData,
    verify_freshness: bool,
) -> GameplayChartLoadLogEntry {
    let file_name = song.simfile_path.file_name().unwrap_or_default();
    if verify_freshness {
        GameplayChartLoadLogEntry::debug(format!("Gameplay cache hit for: {file_name:?}"))
    } else {
        GameplayChartLoadLogEntry::debug(format!(
            "Gameplay cache hit (no freshness check) for: {file_name:?}"
        ))
    }
}

fn gameplay_song_data_load_log_entry(
    song: &SongData,
    report: &GameplaySongDataLoadReport,
) -> GameplayChartLoadLogEntry {
    let file_name = song.simfile_path.file_name().unwrap_or_default();
    let message = format!(
        "Gameplay song data load: source=parse file={:?} parse_ms={:.3} write_ms={:.3} elapsed_ms={:.3}",
        file_name, report.parse_ms, report.write_ms, report.elapsed_ms
    );
    if report.elapsed_ms >= 25.0 {
        GameplayChartLoadLogEntry::info(message)
    } else {
        GameplayChartLoadLogEntry::debug(message)
    }
}

fn gameplay_chart_payload_load_log_entry(
    song: &SongData,
    report: &GameplayChartLoadReport,
) -> GameplayChartLoadLogEntry {
    let message = format!(
        "Gameplay chart payload load: song='{}' requested={} load_ms={:.3} materialize_ms={:.3} elapsed_ms={:.3}",
        song.title,
        report.requested_count,
        report.load_ms,
        report.materialize_ms,
        report.elapsed_ms
    );
    if report.elapsed_ms >= 25.0 {
        GameplayChartLoadLogEntry::info(message)
    } else {
        GameplayChartLoadLogEntry::debug(message)
    }
}

/// Load song-local chart timing before compiling Lua. Decode cached payloads
/// one at a time; never retain unselected notes or expand their gameplay data.
/// Cache misses parse at song load, never during gameplay updates.
pub fn load_chart_timings(
    song: &SongData,
    options: &GameplayChartLoadOptions<'_>,
    music_len: impl FnOnce(Option<&Path>) -> f32,
) -> Result<Vec<TimingData>, String> {
    Ok(load_chart_timing_and_notes(song, options, music_len)?
        .into_iter()
        .map(|(timing, _, _)| timing)
        .collect())
}

/// Share the same payload read for Lua chart timing and note-derived getters.
pub fn load_chart_timing_and_notes(
    song: &SongData,
    options: &GameplayChartLoadOptions<'_>,
    music_len: impl FnOnce(Option<&Path>) -> f32,
) -> Result<Vec<(TimingData, Vec<u8>, Vec<f32>)>, String> {
    Ok(load_song_lua_chart_data(song, options, music_len)?.charts)
}

pub struct SongLuaChartData {
    pub charts: Vec<(TimingData, Vec<u8>, Vec<f32>)>,
    pub native_steps: Vec<crate::song::NativeStep>,
}

pub fn load_song_lua_chart_data(
    song: &SongData,
    options: &GameplayChartLoadOptions<'_>,
    music_len: impl FnOnce(Option<&Path>) -> f32,
) -> Result<SongLuaChartData, String> {
    if options.allow_cache_read {
        let cached = (|| {
            let cache_path = song_cache_path(options.cache_dir, &song.simfile_path).ok()?;
            let (cached_song, payload_start, mut file, mut buffer) = load_cached_song_for_gameplay(
                &song.simfile_path, &cache_path, options.verify_cache_freshness,
            )?;
            if cached_song.chart_payloads.len() != song.charts.len() {
                return None;
            }
            let charts = cached_song
                .chart_payloads
                .into_iter()
                .map(|entry| {
                    let payload = read_cached_chart_payload(&mut file, &mut buffer, payload_start, entry)?;
                    Some((
                        TimingData::from_segments(
                            -payload.offset,
                            options.global_offset_seconds,
                            &payload.timing_segments.into(),
                            &[],
                        ),
                        payload.notes,
                        payload.row_to_beat,
                    ))
                })
                .collect::<Option<Vec<_>>>()?;
            Some(SongLuaChartData { charts, native_steps: cached_song.data.native_steps })
        })();
        if let Some(timings) = cached {
            return Ok(timings);
        }
    }
    let data = parse_song_data_file(
        &song.simfile_path, options.parse_options, options.global_offset_seconds, music_len,
    )?;
    if data.charts.len() != song.charts.len() {
        return Err("song charts changed before loading Lua timing".into());
    }
    let charts = data
        .charts
        .into_iter()
        .map(|chart| {
            (
                TimingData::from_segments(
                    -chart.offset,
                    options.global_offset_seconds,
                    &chart.timing_segments.into(),
                    &[],
                ),
                chart.notes,
                chart.row_to_beat,
            )
        })
        .collect();
    Ok(SongLuaChartData { charts, native_steps: data.native_steps })
}

pub fn load_gameplay_charts_with_options<F>(
    song: &SongData,
    requested_chart_ixs: &[usize],
    options: &GameplayChartLoadOptions<'_>,
    music_len: F,
) -> Result<GameplayChartLoadResult, String>
where
    F: FnOnce(Option<&Path>) -> f32,
{
    let started = Instant::now();
    let mut warnings = Vec::new();
    let load_started = Instant::now();
    if options.allow_cache_read
        && let Some(charts) =
            load_gameplay_charts_from_cache_dir(song, requested_chart_ixs, options, &mut warnings)
    {
        let load_ms = load_started.elapsed().as_secs_f64() * 1000.0;
        return Ok(GameplayChartLoadResult {
            charts,
            report: GameplayChartLoadReport {
                source: GameplayChartLoadSource::Cache {
                    verify_freshness: options.verify_cache_freshness,
                },
                requested_count: requested_chart_ixs.len(),
                load_ms,
                materialize_ms: 0.0,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                song_data_load: None,
                warnings,
            },
        });
    }

    let (mut song_data, song_data_load) = load_gameplay_song_data_with_options(
        &song.simfile_path,
        options,
        &mut warnings,
        music_len,
    )?;
    let load_ms = load_started.elapsed().as_secs_f64() * 1000.0;
    let build_started = Instant::now();
    let charts = take_requested_gameplay_charts(
        &mut song_data,
        requested_chart_ixs,
        options.global_offset_seconds,
    )?;
    let materialize_ms = build_started.elapsed().as_secs_f64() * 1000.0;
    Ok(GameplayChartLoadResult {
        charts,
        report: GameplayChartLoadReport {
            source: GameplayChartLoadSource::Parse,
            requested_count: requested_chart_ixs.len(),
            load_ms,
            materialize_ms,
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            song_data_load: Some(song_data_load),
            warnings,
        },
    })
}

pub fn load_sync_analysis_chart_with_options<F>(
    song: &SongData,
    chart_ix: usize,
    options: &GameplayChartLoadOptions<'_>,
    music_len: F,
) -> Result<GameplayChartLoadResult, String>
where
    F: FnOnce(Option<&Path>) -> f32,
{
    let mut result = load_gameplay_charts_with_options(song, &[chart_ix], options, music_len)?;
    if result.charts.len() == 1 {
        return Ok(result);
    }
    result.charts.clear();
    Err(format!("Chart index {chart_ix} out of range"))
}

pub fn gameplay_song_cache_path(
    cache_dir: &Path,
    simfile_path: &Path,
    warnings: &mut Vec<GameplayChartLoadWarning>,
) -> Option<PathBuf> {
    match song_cache_path(cache_dir, simfile_path) {
        Ok(path) => Some(path),
        Err(error) => {
            warnings.push(GameplayChartLoadWarning::CachePath {
                path: simfile_path.to_path_buf(),
                error: error.to_string(),
            });
            None
        }
    }
}

fn load_gameplay_charts_from_cache_dir(
    song: &SongData,
    requested_chart_ixs: &[usize],
    options: &GameplayChartLoadOptions<'_>,
    warnings: &mut Vec<GameplayChartLoadWarning>,
) -> Option<Vec<GameplayChartData>> {
    let cache_path = gameplay_song_cache_path(options.cache_dir, &song.simfile_path, warnings)?;
    load_gameplay_charts_cache_file(
        song,
        &cache_path,
        requested_chart_ixs,
        options.global_offset_seconds,
        options.verify_cache_freshness,
    )
}

fn load_gameplay_song_data_with_options<F>(
    simfile_path: &Path,
    options: &GameplayChartLoadOptions<'_>,
    warnings: &mut Vec<GameplayChartLoadWarning>,
    music_len: F,
) -> Result<(SerializableSongData, GameplaySongDataLoadReport), String>
where
    F: FnOnce(Option<&Path>) -> f32,
{
    let started = Instant::now();
    let parse_started = Instant::now();
    let song_data = parse_song_data_file(
        simfile_path,
        options.parse_options,
        options.global_offset_seconds,
        music_len,
    )?;
    let parse_ms = parse_started.elapsed().as_secs_f64() * 1000.0;
    let write_started = Instant::now();
    if options.allow_cache_write
        && let Some(cache_path) =
            gameplay_song_cache_path(options.cache_dir, simfile_path, warnings)
        && let Err(error) =
            write_song_cache_file(&cache_path, &song_data, options.global_offset_seconds)
    {
        warnings.push(GameplayChartLoadWarning::CacheWrite {
            simfile_name: Path::new(&song_data.simfile_path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            error: error.to_string(),
        });
    }
    let write_ms = write_started.elapsed().as_secs_f64() * 1000.0;
    Ok((
        song_data,
        GameplaySongDataLoadReport {
            parse_ms,
            write_ms,
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        },
    ))
}

pub(crate) fn path_hash(path: &Path) -> u64 {
    xxh64(0, path.to_string_lossy().as_bytes())
}

fn file_metadata_hash(path: &Path) -> Result<u64, std::io::Error> {
    Ok(stamp_hash(FileStamp::from(&fs::metadata(path)?)))
}

const fn stamp_hash(stamp: FileStamp) -> u64 {
    stamp.modified.wrapping_add(stamp.len)
}

fn get_song_directory_hash(simfile_path: &Path) -> Result<u64, std::io::Error> {
    let parent = simfile_path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "simfile path has no parent directory",
        )
    })?;
    let dir = parent.canonicalize()?;
    let mut hash = path_hash(&dir);
    let mut listing = Listing::open(&dir)?;
    let mut name = String::new();
    while let Some(entry) = listing.next_entry() {
        let entry = entry?;
        name.clear();
        entry.push_name(&mut name);
        hash = hash.wrapping_add(directory_entry_hash(&dir, &name, &entry)?);
    }
    Ok(hash)
}

/// One entry's part of the hash that tells whether a song folder changed. A
/// name that is not Unicode is empty.
pub(crate) fn directory_entry_hash(
    dir: &Path,
    name: &str,
    entry: &Entry<'_>,
) -> Result<u64, std::io::Error> {
    if name.starts_with("._") {
        return Ok(0);
    }
    // Windows enumeration supplies regular-file metadata. Directory lengths
    // can differ from path metadata, and links must follow their targets;
    // preserve the original query for both and for unavailable metadata.
    let is_file = entry.kind() == EntryKind::File;
    match is_file.then(|| entry.stamp()) {
        Some(Ok(stamp)) => Ok(stamp_hash(stamp)),
        _ => file_metadata_hash(&dir.join(entry.file_name())),
    }
}

/// Every file the cached song refers to.
fn cached_song_files(data: &CachedSongMeta) -> impl Iterator<Item = &str> + Clone {
    let changes = data
        .background_changes
        .iter()
        .chain(&data.background_layer2_changes)
        .flat_map(|change| {
            let target = match &change.target {
                SerializableSongBackgroundChangeTarget::File(path) => Some(path.as_str()),
                SerializableSongBackgroundChangeTarget::Animation(_)
                | SerializableSongBackgroundChangeTarget::NoSongBg
                | SerializableSongBackgroundChangeTarget::Random => None,
            };
            target.into_iter().chain(change.file2.as_deref())
        });
    let foreground = data.foreground_changes.iter().map(|change| &*change.path);
    let foreground_lua = data
        .foreground_lua_changes
        .iter()
        .map(|change| &*change.path);
    let background_lua = data
        .background_lua_changes
        .iter()
        .map(|change| &*change.path);
    // Most charts inherit the song's music, which is listed once.
    let chart_music = data
        .charts
        .iter()
        .map(|chart| chart.music_path.as_deref())
        .filter(|&path| path != data.music_path.as_deref())
        .flatten();
    let song = [
        &data.banner_path,
        &data.background_path,
        &data.cdtitle_path,
        &data.music_path,
    ];
    changes
        .chain(foreground)
        .chain(foreground_lua)
        .chain(background_lua)
        .chain(chart_music)
        .chain(song.into_iter().filter_map(|path| path.as_deref()))
}

fn cached_song_files_exist(data: &CachedSongMeta, folder: &mut SongFolder<'_>) -> bool {
    let mut files = cached_song_files(data).map(str::trim);
    folder.expect(files.clone());
    files.all(|path| !path.is_empty() && folder.has_file(path))
}

#[cfg(test)]
fn load_cached_song_base(cache_path: &Path) -> Option<(CachedSong, u64)> {
    let mut entries = FolderEntries::default();
    let mut folder = SongFolder::new(Path::new(""), false, &mut entries);
    load_cached_song_base_in(&mut folder, cache_path, &mut Vec::new())
}

fn load_cached_song_base_in(
    folder: &mut SongFolder<'_>,
    cache_path: &Path,
    buffer: &mut Vec<u8>,
) -> Option<(CachedSong, u64)> {
    let mut file = fs::File::open(cache_path).ok()?;
    read_cached_song_base(folder, &mut file, buffer)
}

fn read_cached_song_base(
    folder: &mut SongFolder<'_>,
    file: &mut fs::File,
    buffer: &mut Vec<u8>,
) -> Option<(CachedSong, u64)> {
    let header = read_song_cache_header(file, buffer)?;
    let payload_start = (SONG_CACHE_PREFIX_BYTES + header.len()) as u64;
    Some((decode_cached_song_header(folder, header)?, payload_start))
}

/// Reads a cache file up to the end of its header. The first read usually gets
/// all of it.
fn read_song_cache_header<'b>(file: &mut fs::File, buffer: &'b mut Vec<u8>) -> Option<&'b [u8]> {
    if buffer.len() < FIRST_SONG_CACHE_READ_BYTES {
        buffer.resize(FIRST_SONG_CACHE_READ_BYTES, 0);
    }
    let mut filled = read_at_least(file, buffer, 0, SONG_CACHE_PREFIX_BYTES)?;
    if buffer[..8] != SONG_CACHE_MAGIC {
        return None;
    }
    let header_len = u64::from_le_bytes(buffer[8..16].try_into().ok()?);
    if header_len == 0 || header_len > MAX_SONG_CACHE_HEADER_BYTES as u64 {
        return None;
    }
    if header_len > MAX_UNCHECKED_CACHE_HEADER_BYTES
        && header_len > file.metadata().ok()?.len().saturating_sub(16)
    {
        return None;
    }
    let end = SONG_CACHE_PREFIX_BYTES + usize::try_from(header_len).ok()?;
    if end > filled {
        if end > buffer.len() {
            buffer.resize(end, 0);
        }
        filled = read_at_least(file, buffer, filled, end)?;
    }
    debug_assert!(filled >= end);
    Some(&buffer[SONG_CACHE_PREFIX_BYTES..end])
}

/// Reads until `buffer` holds `wanted` bytes, taking what else the last read
/// returned. `None` when the file ends before that.
fn read_at_least(
    file: &mut fs::File,
    buffer: &mut [u8],
    mut filled: usize,
    wanted: usize,
) -> Option<usize> {
    while filled < wanted {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => return None,
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(filled)
}

fn decode_cached_song_header(folder: &mut SongFolder<'_>, header: &[u8]) -> Option<CachedSong> {
    // `cache_version` is the first encoded field. Reject incompatible layouts
    // before bincode can interpret their variable-length fields.
    if header.first().copied() != Some(SONG_CACHE_VERSION) {
        return None;
    }
    let Ok((cached_song, _)) = bincode::decode_from_slice::<CachedSong, _>(
        header,
        bincode::config::standard().with_limit::<MAX_SONG_CACHE_HEADER_BYTES>(),
    ) else {
        return None;
    };

    if cached_song.cache_version != SONG_CACHE_VERSION
        || cached_song.rssp_version != rssp::RSSP_VERSION
        || cached_song.mono_threshold != SONG_ANALYSIS_MONO_THRESHOLD
        || !cached_song_files_exist(&cached_song.data, folder)
    {
        return None;
    }
    Some(cached_song)
}

#[cfg(test)]
fn load_cached_song(path: &Path, cache_path: &Path, verify_freshness: bool) -> Option<CachedSong> {
    let mut entries = FolderEntries::default();
    let mut folder = SongFolder::new(path, verify_freshness, &mut entries);
    load_cached_song_in(&mut folder, cache_path, verify_freshness, &mut Vec::new())
}

fn load_cached_song_in(
    folder: &mut SongFolder<'_>,
    cache_path: &Path,
    verify_freshness: bool,
    header: &mut Vec<u8>,
) -> Option<CachedSong> {
    let (cached_song, _) = load_cached_song_base_in(folder, cache_path, header)?;
    if verify_freshness {
        validate_directory_hash(folder, &cached_song)?;
    }
    Some(cached_song)
}

fn load_cached_song_for_gameplay(
    path: &Path,
    cache_path: &Path,
    verify_freshness: bool,
) -> Option<(CachedSong, u64, fs::File, Vec<u8>)> {
    // Keep the header's file handle and byte allocation for subsequent chart
    // reads. The decoded header and payloads own their data independently.
    let mut file = fs::File::open(cache_path).ok()?;
    let mut buffer = Vec::new();
    let mut entries = FolderEntries::default();
    let mut folder = SongFolder::new(path, verify_freshness, &mut entries);
    let (cached_song, payload_start) = read_cached_song_base(&mut folder, &mut file, &mut buffer)?;
    if verify_freshness {
        validate_directory_hash(&mut folder, &cached_song)?;
    }
    Some((cached_song, payload_start, file, buffer))
}

fn validate_directory_hash(folder: &mut SongFolder<'_>, cached_song: &CachedSong) -> Option<()> {
    let entries = folder.freshness()?;
    let hash = path_hash(&folder.canonical_dir().ok()?).wrapping_add(entries);
    (cached_song.directory_hash == hash).then_some(())
}

fn read_cached_chart_payload(
    file: &mut fs::File,
    buffer: &mut Vec<u8>,
    payload_start: u64,
    entry: CachedChartPayloadIndex,
) -> Option<CachedChartPayload> {
    if file
        .seek(SeekFrom::Start(payload_start.saturating_add(entry.offset)))
        .is_err()
    {
        return None;
    }
    let len = usize::try_from(entry.len).ok()?;
    buffer.resize(len, 0);
    if file.read_exact(buffer).is_err() {
        return None;
    }
    let Ok((payload, _)) =
        bincode::decode_from_slice::<CachedChartPayload, _>(buffer, bincode::config::standard())
    else {
        return None;
    };
    Some(payload)
}

#[cfg(test)]
mod tests {
    mod data_churn {
        include!("cache_perf.rs");
    }
    use super::*;
    use deadsync_rules::timing::{
        FakeSegment, SpeedUnit, TimeSignatureSegment, TimingData, TimingSegments,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn radar_terms_use_chords_hold_heads_subdivisions_and_fixed_eight_beat_windows() {
        let beats = [0.0, 0.25, 0.5, 1.0, 8.0, 9.0, 12.0];
        let make = |row_index, column, note_type, tail_row_index| CachedParsedNote {
            player: 0, row_index, column, note_type, tail_row_index,
        };
        let mut notes = vec![
            make(0, 0, CachedNoteType::Tap, None),
            make(0, 1, CachedNoteType::Hold, Some(3)),
            make(1, 0, CachedNoteType::Mine, None),
            make(2, 2, CachedNoteType::Tap, None),
            make(3, 3, CachedNoteType::Roll, Some(4)),
            make(4, 0, CachedNoteType::Tap, None),
            make(5, 1, CachedNoteType::Fake, None),
            make(6, 2, CachedNoteType::Mine, None),
        ];
        assert_eq!(build_chart_radar_numerators(&notes, &beats), [1.0, 0.75, 1.0, 1.0, 0.5]);
        notes.reverse();
        assert_eq!(build_chart_radar_numerators(&notes, &beats), [1.0, 0.75, 1.0, 1.0, 0.5]);
        assert_eq!(build_chart_radar_numerators(&[], &beats), [0.0; 5]);
    }

    #[test]
    fn cached_metadata_matches_full_timing_with_visual_segments_and_fakes() {
        for visual_count in [0, 1, 32, 256] {
            for reversed in [false, true] {
                let mut chart = test_serializable_chart("dance-single", "Hard", 0, None);
                chart.offset = 0.25;
                chart.notes = b"1000\n".to_vec();
                chart.chart_attacks = Some("mod,0,1".into());
                chart.measure_nps_vec = vec![1.0; 32];
                chart.row_to_beat = (0..64).map(|row| row as f32).collect();
                chart.parsed_notes = (0..64)
                    .map(|row| CachedParsedNote {
                        player: 0,
                        row_index: row,
                        column: 0,
                        note_type: match row % 4 {
                            0 => CachedNoteType::Tap,
                            1 => CachedNoteType::Hold,
                            2 => CachedNoteType::Roll,
                            _ => CachedNoteType::Mine,
                        },
                        tail_row_index: Some(row + 1),
                    })
                    .collect();
                let segments = &mut chart.timing_segments;
                segments.beat0_offset_adjust = 0.125;
                segments.bpms = vec![(0.0, 120.0), (16.0, 180.0)];
                segments.stops = vec![(4.0, 0.5), (12.0, 0.25)];
                segments.delays = vec![(6.0, 0.25), (13.0, 0.5)];
                segments.warps = vec![(8.0, 2.0), (20.0, 4.0)];
                segments.fakes = vec![(2.0, 2.0), (18.0, 3.0)];
                segments.speeds = (0..visual_count)
                    .map(|index| CachedSpeedSegment {
                        beat: index as f32,
                        ratio: 1.5,
                        delay: 0.5,
                        unit: CachedSpeedUnit::Seconds,
                    })
                    .collect();
                segments.scrolls = (0..visual_count)
                    .map(|index| (index as f32, -1.0))
                    .collect();
                segments.time_signatures = vec![(0.0, 3, 4), (8.0, 7, 8)];
                segments.tickcounts = vec![(0.0, 4), (8.0, 8)];
                segments.combos = vec![(0.0, 1, 1), (8.0, 3, 2)];
                if reversed {
                    segments.bpms.reverse();
                    segments.stops.reverse();
                    segments.delays.reverse();
                    segments.warps.reverse();
                    segments.fakes.reverse();
                    segments.speeds.reverse();
                    segments.scrolls.reverse();
                }
                for offset in [-0.25, 0.0, 0.125] {
                    let full_segments: TimingSegments = chart.timing_segments.clone().into();
                    let full_timing = TimingData::from_segments(
                        -chart.offset,
                        offset,
                        &full_segments,
                        &chart.row_to_beat,
                    );
                    let expected_totals =
                        build_chart_totals_with_rows(&chart.parsed_notes, &full_timing, |row| {
                            chart.row_to_beat.get(row).copied()
                        });
                    let cached = build_cached_chart_meta(&chart, offset);
                    let original = build_chart_meta(chart.clone(), offset);
                    assert_eq!(original.radar_numerators, cached.radar_numerators);
                    assert_eq!(
                        original.measure_seconds_vec,
                        build_measure_seconds(&full_timing, chart.measure_nps_vec.len())
                    );
                    assert_eq!(
                        original.first_second.to_bits(),
                        0.0_f32.min(full_timing.get_time_for_beat(0.0)).to_bits()
                    );
                    assert_eq!(
                        (
                            original.possible_grade_points,
                            original.holds_total,
                            original.rolls_total,
                            original.mines_total
                        ),
                        expected_totals
                    );
                    assert_eq!(cached.measure_seconds_vec, original.measure_seconds_vec);
                    assert_eq!(cached.first_second, original.first_second);
                    assert_eq!(cached.has_note_data, original.has_note_data);
                    assert_eq!(cached.has_chart_attacks, original.has_chart_attacks);
                    assert_eq!(cached.possible_grade_points, original.possible_grade_points);
                    assert_eq!(cached.holds_total, original.holds_total);
                    assert_eq!(cached.rolls_total, original.rolls_total);
                    assert_eq!(cached.mines_total, original.mines_total);
                }
            }
        }
    }

    #[test]
    fn foreground_name_survives_cache() {
        let change = SongForegroundLuaChange {
            start_beat: 4.0,
            path: PathBuf::from("resolved/Default.lua"),
            name: "./scripts".into(),
        };
        let serialized = SerializableSongForegroundLuaChange::from(&change);
        let bytes = bincode::encode_to_vec(serialized, bincode::config::standard()).expect("encode foreground");
        let (decoded, used) = bincode::decode_from_slice::<SerializableSongForegroundLuaChange, _>(
            &bytes, bincode::config::standard(),
        ).expect("decode foreground");
        assert_eq!(used, bytes.len());
        let restored = SongForegroundLuaChange::from(decoded);
        assert_eq!(restored.name, change.name);
        assert_eq!(restored.path, change.path);
        assert_eq!(restored.start_beat, change.start_beat);
    }

    #[test]
    fn cached_note_round_trips_to_parsed_note() {
        let source = ParsedNote {
            player: 0,
            row_index: 12,
            column: 2,
            note_type: NoteType::Roll,
            tail_row_index: Some(36),
        };

        let cached = CachedParsedNote::from(&source);
        let parsed = ParsedNote::from(cached);

        assert_eq!(parsed, source);
    }

    #[test]
    fn cached_timing_round_trips_speed_and_signature_data() {
        let mut segments = TimingSegments::default();
        segments.beat0_offset_adjust = 0.25;
        segments.bpms = vec![(0.0, 120.0)];
        segments.speeds = vec![SpeedSegment {
            beat: 4.0,
            ratio: 2.0,
            delay: 0.5,
            unit: SpeedUnit::Seconds,
        }];
        segments.time_signatures = vec![TimeSignatureSegment {
            beat: 8.0,
            numerator: 3,
            denominator: 4,
        }];
        segments.tickcounts = vec![TickcountSegment {
            beat: 12.0,
            ticks: 8,
        }];
        segments.combos = vec![ComboSegment {
            beat: 16.0,
            combo: 3,
            miss_combo: 2,
        }];

        let round_trip = TimingSegments::from(CachedTimingSegments::from(&segments));

        assert_eq!(round_trip.beat0_offset_adjust, 0.25);
        assert_eq!(round_trip.bpms, vec![(0.0, 120.0)]);
        assert_eq!(round_trip.speeds[0].unit, SpeedUnit::Seconds);
        assert_eq!(round_trip.time_signatures[0].numerator, 3);
        assert_eq!(round_trip.tickcounts[0].beat, 12.0);
        assert_eq!(round_trip.tickcounts[0].ticks, 8);
        assert_eq!(round_trip.combos[0].beat, 16.0);
        assert_eq!(round_trip.combos[0].combo, 3);
        assert_eq!(round_trip.combos[0].miss_combo, 2);
    }

    #[test]
    fn direct_rssp_timing_cache_matches_two_stage_conversion() {
        let source = rssp::timing::TimingSegments {
            beat0_offset_adjust: 0.25,
            bpms: vec![(0.0, 120.0), (8.0, 180.0)],
            stops: vec![(4.0, 0.5)],
            delays: vec![(6.0, 0.25)],
            warps: vec![(12.0, 2.0)],
            speeds: vec![(2.0, 1.5, 0.5, rssp::timing::SpeedUnit::Seconds)],
            scrolls: vec![(10.0, -1.0)],
            fakes: vec![(16.0, 4.0)],
        };
        let time_signatures = vec![TimeSignatureSegment {
            beat: 0.0,
            numerator: 4,
            denominator: 4,
        }];
        let tickcounts = vec![TickcountSegment {
            beat: 0.0,
            ticks: 4,
        }];
        let combos = vec![ComboSegment {
            beat: 0.0,
            combo: 1,
            miss_combo: 1,
        }];

        let mut expanded = crate::timing::timing_segments_from_rssp(&source);
        expanded.time_signatures = time_signatures.clone();
        expanded.tickcounts = tickcounts.clone();
        expanded.combos = combos.clone();
        let expected = CachedTimingSegments::from(&expanded);
        let actual = CachedTimingSegments::from_rssp(
            &source,
            time_signatures
                .into_iter()
                .map(|segment| (segment.beat, segment.numerator, segment.denominator))
                .collect(),
            tickcounts
                .into_iter()
                .map(|segment| (segment.beat, segment.ticks))
                .collect(),
            combos
                .into_iter()
                .map(|segment| (segment.beat, segment.combo, segment.miss_combo))
                .collect(),
        );
        let owned = CachedTimingSegments::from_rssp_owned(
            Arc::new(source.clone()),
            vec![(0.0, 4, 4)],
            vec![(0.0, 4)],
            vec![(0.0, 1, 1)],
        );
        let shared_source = Arc::new(source);
        let shared_copy = Arc::clone(&shared_source);
        let shared = CachedTimingSegments::from_rssp_owned(
            shared_source,
            vec![(0.0, 4, 4)],
            vec![(0.0, 4)],
            vec![(0.0, 1, 1)],
        );
        drop(shared_copy);
        let expected = bincode::encode_to_vec(expected, bincode::config::standard()).unwrap();
        let actual = bincode::encode_to_vec(actual, bincode::config::standard()).unwrap();
        let owned = bincode::encode_to_vec(owned, bincode::config::standard()).unwrap();
        let shared = bincode::encode_to_vec(shared, bincode::config::standard()).unwrap();

        assert_eq!(actual, expected);
        assert_eq!(owned, expected);
        assert_eq!(shared, expected);
    }

    #[test]
    fn chart_display_bpm_parses_cache_shape() {
        assert!(matches!(
            parse_chart_display_bpm(Some("*")),
            Some(CachedChartDisplayBpm::Random)
        ));
        assert!(matches!(
            parse_chart_display_bpm(Some("240:120")),
            Some(CachedChartDisplayBpm::Specified { min, max })
                if min == 120.0 && max == 240.0
        ));
        assert!(parse_chart_display_bpm(Some("0")).is_none());
    }

    #[test]
    fn background_change_round_trips_path_target_and_fields() {
        let mut change = SongBackgroundChange::new(
            12.0,
            SongBackgroundChangeTarget::File(PathBuf::from("bg/movie.mpg")),
        );
        change.rate = 0.5;
        change.effect = "SongBgWithMovieViz".to_string();
        change.file2 = Some(PathBuf::from("bg/overlay.png"));
        change.transition = "FadeRight".to_string();
        change.color1 = Some([1.0, 0.0, 0.0, 1.0]);
        change.color2 = Some([0.0, 0.0, 1.0, 1.0]);

        let restored = SongBackgroundChange::from(SerializableSongBackgroundChange::from(&change));

        assert_eq!(restored.start_beat, change.start_beat);
        assert!(matches!(
            restored.target,
            SongBackgroundChangeTarget::File(ref path) if path == &PathBuf::from("bg/movie.mpg")
        ));
        assert_eq!(restored.rate, 0.5);
        assert_eq!(restored.effect, "SongBgWithMovieViz");
        assert_eq!(restored.file2, Some(PathBuf::from("bg/overlay.png")));
        assert_eq!(restored.transition, "FadeRight");
        assert_eq!(restored.color1, Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(restored.color2, Some([0.0, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn chart_totals_skip_fake_and_unjudgable_notes() {
        let mut segments = TimingSegments::default();
        segments.bpms = vec![(0.0, 120.0)];
        segments.fakes = vec![FakeSegment {
            beat: 2.0,
            length: 1.0,
        }];
        let row_to_beat = vec![0.0, 1.0, 2.0, 3.0];
        let timing = TimingData::from_segments(0.0, 0.0, &segments, &row_to_beat);
        let notes = vec![
            CachedParsedNote {
                player: 0,
                row_index: 0,
                column: 0,
                note_type: CachedNoteType::Tap,
                tail_row_index: None,
            },
            CachedParsedNote {
                player: 0,
                row_index: 1,
                column: 0,
                note_type: CachedNoteType::Hold,
                tail_row_index: Some(3),
            },
            CachedParsedNote {
                player: 0,
                row_index: 2,
                column: 1,
                note_type: CachedNoteType::Mine,
                tail_row_index: None,
            },
            CachedParsedNote {
                player: 0,
                row_index: 3,
                column: 1,
                note_type: CachedNoteType::Fake,
                tail_row_index: None,
            },
        ];

        assert_eq!(build_chart_totals(&notes, &timing), (15, 1, 0, 0));
    }

    #[test]
    fn measure_seconds_use_four_beat_boundaries() {
        let mut segments = TimingSegments::default();
        segments.bpms = vec![(0.0, 120.0)];
        let timing = TimingData::from_segments(0.0, 0.0, &segments, &[]);

        assert_eq!(build_measure_seconds(&timing, 3), vec![0.0, 2.0, 4.0]);
        assert!(!chart_has_attacks(Some("   ")));
        assert!(chart_has_attacks(Some("mod,0,1")));
    }

    #[test]
    fn gameplay_chart_payload_builds_timing_and_notes() {
        let mut segments = TimingSegments::default();
        segments.bpms = vec![(0.0, 120.0)];
        let payload = CachedChartPayload {
            offset: 0.25,
            notes: b"1000\n".to_vec(),
            parsed_notes: vec![CachedParsedNote {
                player: 0,
                row_index: 0,
                column: 0,
                note_type: CachedNoteType::Tap,
                tail_row_index: None,
            }],
            row_to_beat: vec![0.0],
            timing_segments: CachedTimingSegments::from(&segments),
            chart_attacks: Some("mod,0,1".to_string()),
        };

        let chart = build_gameplay_chart_from_payload(payload, 0.0);

        assert_eq!(chart.notes, b"1000\n");
        assert_eq!(chart.parsed_notes.len(), 1);
        assert_eq!(chart.parsed_notes[0].note_type, NoteType::Tap);
        assert_eq!(chart.row_to_beat, vec![0.0]);
        assert_eq!(chart.timing_segments.bpms, vec![(0.0, 120.0)]);
        assert_eq!(chart.chart_attacks.as_deref(), Some("mod,0,1"));
        assert_eq!(chart.timing.get_time_for_beat(0.0), -0.25);
    }

    #[test]
    fn requested_gameplay_charts_preserve_requested_order() {
        let mut song = cached_song(Path::new("song.sm"));
        let mut first = test_serializable_chart("dance-single", "Challenge", 0, None);
        first.notes = b"first".to_vec();
        let mut second = test_serializable_chart("dance-single", "Hard", 1, None);
        second.notes = b"second".to_vec();
        song.charts = vec![first, second];

        let charts = build_requested_gameplay_charts(&song, &[1, 0], 0.0).unwrap();

        assert_eq!(charts[0].notes, b"second");
        assert_eq!(charts[1].notes, b"first");
    }

    #[test]
    fn requested_gameplay_charts_reject_out_of_range_index() {
        let mut song = cached_song(Path::new("song.sm"));
        song.charts = vec![test_serializable_chart(
            "dance-single",
            "Challenge",
            0,
            None,
        )];

        assert_eq!(
            build_requested_gameplay_charts(&song, &[1], 0.0).unwrap_err(),
            "Chart index 1 out of range"
        );
    }

    #[test]
    fn duplicate_cached_chart_requests_load_once_and_preserve_order() {
        let loads = std::cell::Cell::new(0usize);
        let charts = collect_requested_cached_charts(&[2, 2, 1, 2], |chart_ix| {
            loads.set(loads.get() + 1);
            let segments = TimingSegments::default();
            Some(build_gameplay_chart_from_payload(
                CachedChartPayload {
                    offset: 0.0,
                    notes: vec![chart_ix as u8],
                    parsed_notes: Vec::new(),
                    row_to_beat: Vec::new(),
                    timing_segments: CachedTimingSegments::from(&segments),
                    chart_attacks: None,
                },
                0.0,
            ))
        })
        .unwrap();

        assert_eq!(loads.get(), 2);
        assert_eq!(
            charts
                .iter()
                .map(|chart| chart.notes.as_slice())
                .collect::<Vec<_>>(),
            [&[2][..], &[2][..], &[1][..], &[2][..],]
        );
    }

    #[test]
    fn gameplay_cache_reuses_read_buffer_without_mixing_payloads() {
        let root = test_dir("gameplay-payload-reader");
        let simfile = root.join("song.sm");
        let cache_path = root.join("cache.bin");
        fs::write(&simfile, b"#TITLE:Payload reader;").unwrap();
        let mut data = cached_song(&simfile);
        let mut short = test_serializable_chart("dance-single", "Easy", 0, None);
        short.notes = b"1000\n".to_vec();
        let mut long = test_serializable_chart("dance-single", "Hard", 1, None);
        long.notes = b"0100\n".repeat(4096);
        let mut last = test_serializable_chart("dance-single", "Challenge", 2, None);
        last.notes = b"0010\n".repeat(7);
        data.charts = vec![short, long, last];

        write_song_cache_file(&cache_path, &data, 0.0).unwrap();
        let song = build_song_meta(data.clone(), 0.0);
        let requested = [1, 0, 2, 1];
        let charts =
            load_gameplay_charts_cache_file(&song, &cache_path, &requested, 0.0, false).unwrap();
        for (chart, index) in charts.iter().zip(requested) {
            assert_eq!(chart.notes, data.charts[index].notes);
            assert_eq!(chart.row_to_beat, data.charts[index].row_to_beat);
        }
        assert!(load_gameplay_charts_cache_file(&song, &cache_path, &[3], 0.0, false).is_none());

        // A failed final read must not decode bytes left in the scratch buffer
        // by an earlier, larger payload.
        let file = fs::OpenOptions::new().write(true).open(&cache_path).unwrap();
        file.set_len(file.metadata().unwrap().len() - 1).unwrap();
        drop(file);
        assert!(load_gameplay_charts_cache_file(&song, &cache_path, &[1, 2], 0.0, false).is_none());
        assert!(load_gameplay_charts_cache_file(&song, &cache_path, &[1, 0], 0.0, false).is_some());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn precise_song_bounds_use_non_edit_playable_chart_rows() {
        let mut playable = test_serializable_chart("dance-single", "Challenge", 4, Some(8));
        playable.offset = 1.5;
        let mut song = SerializableSongData {
            simfile_path: "song.sm".to_string(),
            title: String::new(),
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
            min_bpm: 60.0,
            max_bpm: 60.0,
            normalized_bpms: String::new(),
            song_timing: None,
            music_length_seconds: 0.0,
            first_second: 0.0,
            total_length_seconds: 2,
            precise_last_second_seconds: 2.0,
            precise_note_first_second_seconds: None,
            precise_note_last_second_seconds: Some(2.0),
            last_second_hint: 0.0,
            native_steps: Vec::new(),
            charts: vec![
                test_serializable_chart("dance-single", "Edit", 1, None),
                test_serializable_chart("lights-cabinet", "Challenge", 12, None),
                playable,
            ],
        };

        update_precise_song_bounds(&mut song);

        assert_eq!(song.first_second, 2.5);
        assert_eq!(song.precise_last_second_seconds, 6.5);
    }

    #[test]
    fn last_second_hint_survives_song_cache_round_trip() {
        let root = test_dir("last-second-hint-round-trip");
        let simfile = root.join("song.ssc");
        let cache_path = root.join("cache.bin");
        fs::write(&simfile, b"#TITLE:Hint;\n#LASTSECONDHINT:12.75;").unwrap();
        let mut data = cached_song(&simfile);
        data.last_second_hint = 12.75;
        data.total_length_seconds = 12;
        data.charts = vec![test_serializable_chart(
            "dance-single",
            "Challenge",
            4,
            Some(8),
        )];
        update_precise_song_bounds(&mut data);
        assert_eq!(data.precise_last_second_seconds, 12.75);

        write_song_cache_file(&cache_path, &data, 0.125).unwrap();
        let cached = load_cached_song(&simfile, &cache_path, false).unwrap();
        let song = build_song_meta_from_cache(cached.data);
        assert_eq!(song.last_second_hint, 12.75);
        assert_eq!(song.precise_last_second(), 12.75);
        assert_eq!(song.total_length_seconds, 12);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn raw_first_note_bounds_survive_song_cache_round_trip() {
        let root = test_dir("raw-first-note-round-trip");
        for (name, head, tail, first, last) in [
            ("real-zero", Some(0), Some(4), Some(0.0), Some(4.0)),
            ("singleton", Some(4), None, Some(4.0), Some(4.0)),
            ("row-zero-only", Some(0), None, None, None),
            ("empty", None, None, None, None),
        ] {
            let simfile = root.join(format!("{name}.ssc"));
            let cache_path = root.join(format!("{name}.bin"));
            fs::write(&simfile, b"#TITLE:Raw first note;").unwrap();
            let mut data = cached_song(&simfile);
            if let Some(head) = head {
                data.charts.push(test_serializable_chart(
                    "dance-single", "Challenge", head, tail,
                ));
            }
            update_precise_song_bounds(&mut data);
            assert_eq!(data.first_second, 0.0, "{name}");
            assert_eq!(data.precise_note_first_second_seconds, first, "{name}");
            assert_eq!(data.precise_note_last_second_seconds, last, "{name}");

            let uncached = build_song_meta(data.clone(), 0.125);
            write_song_cache_file(&cache_path, &data, 0.125).unwrap();
            let cached = load_cached_song(&simfile, &cache_path, false).unwrap();
            let restored = build_song_meta_from_cache(cached.data);
            for song in [uncached, restored] {
                assert_eq!(song.precise_first_second(), 0.0, "{name}");
                assert_eq!(song.precise_note_first_second_seconds, first, "{name}");
                assert_eq!(song.precise_note_last_second_seconds, last, "{name}");
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn song_clock_survives_cache_round_trip() {
        let root = test_dir("song-clock-round-trip");
        let simfile = root.join("song.ssc");
        let cache_path = root.join("cache.bin");
        fs::write(&simfile, b"#TITLE:Song clock;").expect("write clock simfile");
        let mut data = cached_song(&simfile);
        data.has_lua = true;
        data.offset = 0.25;
        data.song_timing = Some(CachedTimingSegments::from(&TimingSegments {
            bpms: vec![(0.0, 60.0)],
            stops: vec![deadsync_rules::timing::StopSegment {
                beat: 2.0,
                duration: 0.5,
            }],
            delays: vec![deadsync_rules::timing::DelaySegment {
                beat: 3.0,
                duration: 0.25,
            }],
            warps: vec![deadsync_rules::timing::WarpSegment {
                beat: 5.0,
                length: 1.0,
            }],
            ..Default::default()
        }));
        let parsed = build_song_meta(data.clone(), 0.125);
        write_song_cache_file(&cache_path, &data, 0.125).expect("write song clock cache");
        let cached = load_cached_song(&simfile, &cache_path, false).expect("load song clock cache");
        let restored = build_song_meta_from_cache(cached.data);
        for song in [parsed, restored] {
            let timing = song.song_timing.expect("retain global clock");
            let origin = timing.get_time_for_beat_exact(0.0);
            assert_eq!(origin, -0.25);
            assert!(timing.get_song_position(origin + 2.25).is_in_freeze);
            assert!(timing.get_song_position(origin + 3.6).is_in_delay);
            assert_eq!(timing.get_song_position(origin + 6.0).beat, 6.25);
        }
        fs::remove_dir_all(root).expect("remove clock fixture");
    }

    #[test]
    fn matrix_profile_survives_song_cache_round_trip() {
        let root = test_dir("matrix-profile-round-trip");
        let simfile = root.join("song.ssc");
        let cache_path = root.join("cache.bin");
        fs::write(&simfile, b"#TITLE:Matrix;").unwrap();
        let mut data = cached_song(&simfile);
        let mut chart = test_serializable_chart("dance-single", "Challenge", 0, None);
        chart.matrix_rating = 12.34;
        chart.matrix_profile = Box::new([CachedMatrixInput {
            effective_bpm: 225.0,
            measures: 48,
        }]);
        data.charts = vec![chart];

        write_song_cache_file(&cache_path, &data, 0.0).unwrap();
        let cached = load_cached_song(&simfile, &cache_path, false).unwrap();
        let song = build_song_meta_from_cache(cached.data);

        assert_eq!(song.charts[0].matrix_rating, 12.34);
        assert_eq!(
            song.charts[0].matrix_profile.as_ref(),
            &[MatrixRatingInput {
                effective_bpm: 225.0,
                measures: 48,
            }]
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn authored_music_survives_parse_and_cache() {
        let root = test_dir("authored-music");
        let simfile = root.join("song.ssc");
        let music = root.join("song.ogg");
        let cache_path = root.join("cache.bin");
        fs::write(&music, b"").unwrap();
        let mut text = String::from("#VERSION:0.83;\n#TITLE:Authored music;\n#MUSIC:song.ogg;\n#BPMS:0=120;\n");
        for (difficulty, tag) in [("Easy", ""), ("Medium", "#MUSIC:song.ogg;\n"),
            ("Challenge", "#MUSIC:./song.ogg;\n")] {
            text.push_str(&format!("#NOTEDATA:;\n#STEPSTYPE:dance-single;\n#DIFFICULTY:{difficulty};\n#METER:1;\n{tag}#NOTES:\n1000\n;\n"));
        }
        fs::write(&simfile, text).unwrap();
        let options = ParseSongOptions::new(Vec::new(), Vec::new(), Vec::new());
        let data = crate::song::parse_song_file(&simfile, &options, |_| 0.0).unwrap();
        let expected = ["", "song.ogg", "./song.ogg"];
        assert_eq!(data.charts.iter().map(|chart| chart.music_file.as_str()).collect::<Vec<_>>(), expected);
        assert!(data.charts.iter().all(|chart| chart.music_path.as_deref().map(Path::new) == Some(music.as_path())));
        let uncached = build_song_meta(data.clone(), 0.0);
        write_song_cache_file(&cache_path, &data, 0.0).unwrap();
        let cached = load_cached_song(&simfile, &cache_path, false).unwrap();
        let restored = build_song_meta_from_cache(cached.data);
        for song in [uncached, restored] {
            assert_eq!(song.charts.iter().map(|chart| chart.music_file.as_str()).collect::<Vec<_>>(), expected);
            assert!(song.charts.iter().all(|chart| chart.music_path.as_deref() == Some(music.as_path())));
        }
    }

    #[test]
    fn borrowed_cache_header_matches_owned_wire_format_and_reuses_storage() {
        let mut data = cached_song(Path::new("songs/pack/song/song.ssc"));
        data.subtitle = "Cache subtitle".to_string();
        data.artist = "Cache artist".to_string();
        data.banner_path = Some("banner.png".to_string());
        data.music_path = Some("music.ogg".to_string());
        data.display_bpm = "120:180".to_string();
        data.normalized_bpms = "0=120,64=180".to_string();
        data.last_second_hint = 12.75;
        let mut chart = test_serializable_chart("dance-single", "Challenge", 4, Some(12));
        chart.description = "Wire-compatible chart".to_string();
        chart.chart_name = "Borrowed header".to_string();
        chart.step_artist = "DeadSync".to_string();
        chart.music_file = "./chart.ogg".to_string();
        chart.music_path = Some("chart.ogg".to_string());
        chart.short_hash = "0123456789abcdef".to_string();
        chart.matrix_profile = Box::new([CachedMatrixInput {
            effective_bpm: 180.0,
            measures: 32,
        }]);
        chart.measure_nps_vec = vec![1.25, 2.5, 3.75];
        chart.display_bpm = Some(CachedChartDisplayBpm::Specified {
            min: 120.0,
            max: 180.0,
        });
        data.charts = vec![chart];
        update_precise_song_bounds(&mut data);
        assert_eq!(data.precise_note_first_second_seconds, Some(4.0));
        let chart_payloads = vec![CachedChartPayloadIndex { offset: 7, len: 41 }];
        let directory_hash = 0x1234_5678_90ab_cdef;

        let owned = CachedSong {
            cache_version: SONG_CACHE_VERSION,
            rssp_version: rssp::RSSP_VERSION.to_string(),
            mono_threshold: SONG_ANALYSIS_MONO_THRESHOLD,
            directory_hash,
            data: build_cached_song_meta(&data, 0.125),
            chart_payloads: chart_payloads.clone(),
        };
        let expected = bincode::encode_to_vec(&owned, bincode::config::standard()).unwrap();
        let mut encoded = Vec::new();
        encode_song_cache_header_with_prefix(
            &data,
            BorrowedCachedCharts::Compute {
                charts: &data.charts,
                global_offset_seconds: 0.125,
            },
            directory_hash,
            &chart_payloads,
            &mut encoded,
        )
        .unwrap();

        assert_eq!(&encoded[..8], &SONG_CACHE_MAGIC);
        assert_eq!(
            u64::from_le_bytes(encoded[8..16].try_into().unwrap()) as usize,
            expected.len()
        );
        assert_eq!(&encoded[16..], expected.as_slice());
        let retained_ptr = encoded.as_ptr();
        let retained_capacity = encoded.capacity();
        let computed = compute_all_chart_metas(&data.charts, 0.125);
        encode_song_cache_header_with_prefix(
            &data,
            BorrowedCachedCharts::Precomputed {
                charts: &data.charts,
                computed: &computed,
            },
            directory_hash,
            &chart_payloads,
            &mut encoded,
        )
        .unwrap();
        assert_eq!(&encoded[16..], expected.as_slice());
        assert_eq!(encoded.as_ptr(), retained_ptr);
        assert_eq!(encoded.capacity(), retained_capacity);
    }

    #[test]
    fn chart_payload_indices_preserve_offsets_and_retain_capacity() {
        let mut data = cached_song(Path::new("song.ssc"));
        data.charts = vec![
            test_serializable_chart("dance-single", "Easy", 3, None),
            test_serializable_chart("dance-single", "Medium", 6, None),
            test_serializable_chart("dance-single", "Hard", 9, None),
        ];
        data.charts[0].notes = b"1000\n".to_vec();
        data.charts[1].notes = b"1000\n0100\n".to_vec();
        data.charts[2].notes = b"1000\n0100\n0010\n".to_vec();
        let mut payload_bytes = Vec::new();
        let mut indices = Vec::new();
        encode_chart_payloads_reused(&data, &mut payload_bytes, &mut indices).unwrap();
        assert_eq!(indices.len(), 3);
        let expected_lens: Vec<u64> = data
            .charts
            .iter()
            .map(|c| {
                bincode::encode_to_vec(
                    BorrowedCachedChartPayload::from(c),
                    bincode::config::standard(),
                )
                .unwrap()
                .len() as u64
            })
            .collect();
        assert_eq!((indices[0].offset, indices[0].len), (0, expected_lens[0]));
        assert_eq!(
            (indices[1].offset, indices[1].len),
            (expected_lens[0], expected_lens[1])
        );
        assert_eq!(
            (indices[2].offset, indices[2].len),
            (expected_lens[0] + expected_lens[1], expected_lens[2])
        );
        assert_eq!(payload_bytes.len() as u64, expected_lens.iter().sum::<u64>());
        let retained_ptr = indices.as_ptr();
        let retained_capacity = indices.capacity();
        let retained_bytes_ptr = payload_bytes.as_ptr();
        let retained_bytes_cap = payload_bytes.capacity();

        data.charts.truncate(1);
        encode_chart_payloads_reused(&data, &mut payload_bytes, &mut indices).unwrap();
        assert_eq!(indices.len(), 1);
        assert_eq!((indices[0].offset, indices[0].len), (0, expected_lens[0]));
        assert_eq!(indices.as_ptr(), retained_ptr);
        assert_eq!(indices.capacity(), retained_capacity);
        assert_eq!(payload_bytes.as_ptr(), retained_bytes_ptr);
        assert_eq!(payload_bytes.capacity(), retained_bytes_cap);
    }

    #[test]
    fn old_cache_version_is_rejected_before_header_decode() {
        let root = test_dir("old-version-header");
        let cache_path = root.join("cache.bin");
        let encoded_header = [
            SONG_CACHE_VERSION - 1,
            253,
            0xff,
            0xff,
            0xff,
            0xff,
            0xff,
            0xff,
        ];
        let mut file = fs::File::create(&cache_path).unwrap();
        file.write_all(&SONG_CACHE_MAGIC).unwrap();
        file.write_all(&(encoded_header.len() as u64).to_le_bytes())
            .unwrap();
        file.write_all(&encoded_header).unwrap();
        drop(file);

        assert!(load_cached_song_base(&cache_path).is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_song_cache_file_is_a_cache_miss() {
        let root = test_dir("missing-cache-file");

        assert!(load_cached_song_base(&root.join("missing.bin")).is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn truncated_song_cache_header_is_a_cache_miss() {
        let root = test_dir("truncated-cache-header");
        let cache_path = root.join("cache.bin");
        let mut file = fs::File::create(&cache_path).unwrap();
        file.write_all(&SONG_CACHE_MAGIC).unwrap();
        file.write_all(&32u64.to_le_bytes()).unwrap();
        file.write_all(&[SONG_CACHE_VERSION, 0, 1]).unwrap();
        drop(file);

        assert!(load_cached_song_base(&cache_path).is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_song_cache_header_is_read_to_its_end() {
        let root = test_dir("cache-header-sizes");
        let cache_path = root.join("cache.bin");
        let first = FIRST_SONG_CACHE_READ_BYTES - SONG_CACHE_PREFIX_BYTES;
        let mut buffer = Vec::new();
        for len in [1, 100, first - 1, first, first + 1, 3 * first, 5] {
            let header = (0..len).map(|index| index as u8).collect::<Vec<_>>();
            for payload in [0, 7, 40_000] {
                let mut bytes = SONG_CACHE_MAGIC.to_vec();
                bytes.extend_from_slice(&(len as u64).to_le_bytes());
                bytes.extend_from_slice(&header);
                bytes.resize(bytes.len() + payload, 0xaa);
                fs::write(&cache_path, &bytes).unwrap();
                let mut file = fs::File::open(&cache_path).unwrap();
                assert_eq!(
                    read_song_cache_header(&mut file, &mut buffer),
                    Some(&header[..])
                );
            }
            for cut in [0, 7, 15, 16, SONG_CACHE_PREFIX_BYTES + len - 1] {
                let mut bytes = SONG_CACHE_MAGIC.to_vec();
                bytes.extend_from_slice(&(len as u64).to_le_bytes());
                bytes.extend_from_slice(&header);
                bytes.truncate(cut);
                fs::write(&cache_path, &bytes).unwrap();
                let mut file = fs::File::open(&cache_path).unwrap();
                assert_eq!(read_song_cache_header(&mut file, &mut buffer), None);
            }
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_listing_gives_the_same_directory_hash() {
        let root = test_dir("listed-directory-hash");
        let song = root.join("Pack").join("Song");
        let simfile = song.join("song.ssc");
        fs::create_dir_all(song.join("folder")).unwrap();
        for index in 0..100 {
            fs::write(song.join(format!("{index}.png")), vec![0; index]).unwrap();
        }
        for name in ["song.ssc", "._song.ssc", "folder/inner.png"] {
            fs::write(song.join(name), name).unwrap();
        }
        let mut entries = FolderEntries::default();
        let options = ParseSongOptions::new(Vec::new(), Vec::new(), Vec::new());
        let library = SongAnalyzer::for_library(&options);
        for packs in [None, library.packs()] {
            let mut folder = SongFolder::new(&simfile, true, &mut entries);
            folder.canonical_simfile(packs).unwrap();
            let listed = folder.freshness().unwrap();
            let hash = path_hash(&folder.canonical_dir().unwrap()).wrapping_add(listed);
            assert_eq!(hash, get_song_directory_hash(&simfile).unwrap());
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn oversized_truncated_cache_header_is_rejected_before_allocation() {
        let root = test_dir("oversized-truncated-cache-header");
        let cache_path = root.join("cache.bin");
        let mut file = fs::File::create(&cache_path).unwrap();
        file.write_all(&SONG_CACHE_MAGIC).unwrap();
        file.write_all(&(MAX_UNCHECKED_CACHE_HEADER_BYTES + 1).to_le_bytes())
            .unwrap();
        drop(file);

        let mut entries = FolderEntries::default();
        let mut folder = SongFolder::new(Path::new(""), false, &mut entries);
        let mut buffer = Vec::new();
        assert!(load_cached_song_base_in(&mut folder, &cache_path, &mut buffer).is_none());
        assert_eq!(buffer.len(), FIRST_SONG_CACHE_READ_BYTES);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn song_cache_path_preserves_the_canonical_hash_layout() {
        let root = test_dir("cache-path-layout");
        let cache_dir = root.join("cache");
        let simfile = root.join("song.ssc");
        fs::write(&simfile, b"#TITLE:Cache Path;").unwrap();

        let canonical_path = simfile.canonicalize().unwrap();
        let hash = format!(
            "{:016x}",
            xxh64(0, canonical_path.to_string_lossy().as_bytes())
        );
        let expected = cache_dir.join(&hash[..2]).join(format!("{hash}.bin"));

        assert_eq!(song_cache_path(&cache_dir, &simfile).unwrap(), expected);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn gameplay_cache_rejects_stale_directory_when_verifying() {
        let root = test_dir("gameplay-stale-directory-verified");
        let simfile = root.join("song.ssc");
        let cache_path = root.join("cache.bin");
        fs::write(&simfile, b"#TITLE:Old;").unwrap();
        write_song_cache_file(&cache_path, &cached_song(&simfile), 0.0).unwrap();

        fs::write(root.join("banner.png"), b"new asset").unwrap();

        assert!(load_cached_song_for_gameplay(&simfile, &cache_path, true).is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn gameplay_cache_keeps_fastload_stale_directory_without_verifying() {
        let root = test_dir("gameplay-stale-directory-fastload");
        let simfile = root.join("song.ssc");
        let cache_path = root.join("cache.bin");
        fs::write(&simfile, b"#TITLE:Old;").unwrap();
        write_song_cache_file(&cache_path, &cached_song(&simfile), 0.0).unwrap();

        fs::write(root.join("banner.png"), b"new asset").unwrap();

        assert!(load_cached_song_for_gameplay(&simfile, &cache_path, false).is_some());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn song_lua_reads_authored_steps_with_cached_timing() {
        use crate::song::NativeStep;

        let root = test_dir("song-lua-catalog");
        let cache_dir = root.join("cache");
        let simfile = root.join("song.sm");
        fs::write(
            &simfile,
            b"#TITLE:Catalog;\n#BPMS:0=120;\n\
              #NOTES:dance-single:First:Hard:9::\n1000\n0001\n;\n\
              #NOTES:dance-solo:Middle:Edit:7::\n100000\n000001\n;\n\
              #NOTES:pump-single:Last:Easy:3::\n01000\n00100\n;\n",
        )
        .unwrap();
        let parse_options = ParseSongOptions::new(Vec::new(), Vec::new(), Vec::new());
        let options = GameplayChartLoadOptions {
            cache_dir: &cache_dir,
            parse_options: &parse_options,
            allow_cache_read: true,
            allow_cache_write: false,
            verify_cache_freshness: false,
            global_offset_seconds: 0.0,
        };
        let data = parse_song_data_file(&simfile, &parse_options, 0.0, |_| 0.0).unwrap();
        let cache_path = song_cache_path(&cache_dir, &simfile).unwrap();
        let song = build_song_meta(data.clone(), 0.0);
        let fresh = load_song_lua_chart_data(&song, &options, |_| 0.0).unwrap();
        let [NativeStep::Playable(0), NativeStep::Unplayed(step), NativeStep::Playable(1)] =
            fresh.native_steps.as_slice()
        else {
            panic!("unexpected Steps catalog: {:?}", fresh.native_steps);
        };
        assert_eq!(step.chart_type, "dance-solo");
        assert_eq!(step.description, "Middle");
        assert_eq!(step.meter, 7);
        write_song_cache_file(&cache_path, &data, 0.0).unwrap();
        fs::write(&simfile, b"#TITLE:Replaced;").unwrap();

        let cached = load_song_lua_chart_data(&song, &options, |_| {
            panic!("cache hit should not parse the simfile")
        })
        .unwrap();
        assert_eq!(cached.native_steps, fresh.native_steps);
        assert_eq!(cached.charts.len(), fresh.charts.len());
        for ((_, notes, beats), (_, fresh_notes, fresh_beats)) in cached.charts.iter().zip(&fresh.charts) {
            assert_eq!(notes, fresh_notes);
            assert_eq!(beats, fresh_beats);
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn gameplay_chart_load_uses_cache_without_parse_fallback() {
        let root = test_dir("gameplay-load-cache-hit");
        let cache_dir = root.join("cache");
        let simfile = root.join("song.ssc");
        fs::write(&simfile, b"#TITLE:Cached;").unwrap();

        let mut data = cached_song(&simfile);
        let mut chart = test_serializable_chart("dance-single", "Challenge", 0, None);
        chart.offset = 1.502;
        chart.notes = b"1000\n".to_vec();
        data.charts = vec![chart];
        let song = build_song_meta(data.clone(), 0.0);
        let cache_path = song_cache_path(&cache_dir, &simfile).unwrap();
        write_song_cache_file(&cache_path, &data, 0.0).unwrap();

        let parse_options = ParseSongOptions::new(Vec::new(), Vec::new(), Vec::new());
        let options = GameplayChartLoadOptions {
            cache_dir: &cache_dir,
            parse_options: &parse_options,
            allow_cache_read: true,
            allow_cache_write: false,
            verify_cache_freshness: false,
            global_offset_seconds: 0.0,
        };

        let result = load_gameplay_charts_with_options(&song, &[0], &options, |_| {
            panic!("cache hit should not parse simfile")
        })
        .unwrap();

        assert_eq!(
            result.report.source,
            GameplayChartLoadSource::Cache {
                verify_freshness: false
            }
        );
        assert_eq!(result.report.requested_count, 1);
        assert!(result.report.song_data_load.is_none());
        assert!(result.report.warnings.is_empty());
        assert_eq!(result.charts[0].notes, b"1000\n");
        assert!((result.charts[0].timing.get_time_for_beat(0.0) + 1.502).abs() < 1e-6);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn runtime_song_debug_logs_follow_capture_flag() {
        let root = test_dir("runtime-song-debug-logs");
        let cache_dir = root.join("cache");
        let simfile = root.join("song.ssc");
        fs::write(&simfile, b"#TITLE:Cached;").unwrap();
        let data = cached_song(&simfile);
        let cache_path = song_cache_path(&cache_dir, &simfile).unwrap();
        write_song_cache_file(&cache_path, &data, 0.0).unwrap();

        let parse_options = ParseSongOptions::new(Vec::new(), Vec::new(), Vec::new());
        let load = |capture_debug_logs| {
            load_song_with_cache_options(
                &simfile,
                &RuntimeSongLoadOptions {
                    cache_dir: &cache_dir,
                    parse_options: &parse_options,
                    fastload: true,
                    cachesongs: true,
                    verify_cache_freshness: false,
                    global_offset_seconds: 0.0,
                    capture_debug_logs,
                },
                |_| panic!("cache hit should not parse simfile"),
            )
            .unwrap()
        };

        let captured = load(true);
        assert!(captured.cache_hit);
        assert_eq!(captured.log_entries.len(), 1);
        assert_eq!(
            captured.log_entries[0].level,
            RuntimeSongLoadLogLevel::Debug
        );

        let suppressed = load(false);
        assert!(suppressed.cache_hit);
        assert!(suppressed.log_entries.is_empty());
        let _ = fs::remove_dir_all(root);
    }

    fn cached_song(path: &Path) -> SerializableSongData {
        SerializableSongData {
            simfile_path: path.to_string_lossy().into_owned(),
            title: "Cache Test".to_string(),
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
            native_steps: Vec::new(),
            charts: Vec::new(),
        }
    }

    fn test_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "deadsync-simfile-cache-{name}-{}-{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_serializable_chart(
        chart_type: &str,
        difficulty: &str,
        row_index: u32,
        tail_row_index: Option<u32>,
    ) -> SerializableChartData {
        let mut segments = TimingSegments::default();
        segments.bpms = vec![(0.0, 60.0)];
        let max_row = tail_row_index.unwrap_or(row_index) as usize;
        SerializableChartData {
            chart_type: chart_type.to_string(),
            difficulty: difficulty.to_string(),
            description: String::new(),
            chart_name: String::new(),
            meter: 1,
            step_artist: String::new(),
            music_file: String::new(),
            music_path: None,
            offset: 0.0,
            notes: Vec::new(),
            parsed_notes: vec![CachedParsedNote {
                player: 0,
                row_index,
                column: 0,
                note_type: CachedNoteType::Tap,
                tail_row_index,
            }],
            row_to_beat: (0..=max_row).map(|row| row as f32).collect(),
            timing_segments: CachedTimingSegments::from(&segments),
            short_hash: String::new(),
            stats: CachedArrowStats {
                total_arrows: 0,
                left: 0,
                down: 0,
                up: 0,
                right: 0,
                total_steps: 0,
                jumps: 0,
                hands: 0,
                mines: 0,
                holds: 0,
                rolls: 0,
                lifts: 0,
                fakes: 0,
                holding: 0,
            },
            tech_counts: CachedTechCounts {
                crossovers: 0,
                half_crossovers: 0,
                full_crossovers: 0,
                footswitches: 0,
                up_footswitches: 0,
                down_footswitches: 0,
                sideswitches: 0,
                jacks: 0,
                brackets: 0,
                doublesteps: 0,
            },
            mines_nonfake: 0,
            stamina_counts: CachedStaminaCounts {
                anchors: 0,
                triangles: 0,
                boxes: 0,
                towers: 0,
                doritos: 0,
                hip_breakers: 0,
                copters: 0,
                spirals: 0,
                candles: 0,
                candle_percent: 0.0,
                staircases: 0,
                mono: 0,
                mono_percent: 0.0,
                sweeps: 0,
            },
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
            chart_attacks: None,
            total_measures: 0,
            measure_nps_vec: Vec::new(),
            display_bpm: None,
            min_bpm: 60.0,
            max_bpm: 60.0,
        }
    }

    mod library_perf {
        include!("cache_library_perf.rs");
    }
}
