use super::{DisplayedChart, State, WheelSortMode, focused_song};
use crate::screens::components::select_music::{music_wheel, request_chip};
use crate::screens::components::shared::panel::{Panel, PanelScreen, address};
use crate::views::{SelectMusicProfileView, SelectMusicSessionView};
use deadlib_render_core::MeshVertex;
use deadsync_chart::{ChartData, SongData};
use std::sync::Arc;

/// The selected wheel row and its charts. The addresses belong to songs that the
/// panel holds on to.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PanelSelection {
    pub(super) wheel_content_generation: u64,
    pub(super) entries: (usize, usize),
    pub(super) selected_index: usize,
    pub(super) focused_song: usize,
    pub(super) charts: [usize; 2],
    pub(super) preferred_difficulty: [usize; 2],
}

impl PanelSelection {
    pub(super) fn new(state: &State, charts: [Option<&ChartData>; 2]) -> Self {
        Self {
            wheel_content_generation: state.wheel_content_generation,
            entries: (address(state.entries.as_slice()), state.entries.len()),
            selected_index: state.selected_index,
            focused_song: focused_song(state).map_or(0, |song| address(&**song)),
            charts: charts.map(|chart| chart.map_or(0, address)),
            preferred_difficulty: [
                state.preferred_difficulty_index,
                state.p2_preferred_difficulty_index,
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct HeaderInput {
    pub(super) screen: PanelScreen,
    pub(super) visual_policy: crate::views::SimplyLoveVisualPolicyView,
    pub(super) session: SelectMusicSessionView,
    pub(super) names: [usize; 2],
    pub(super) avatars: [usize; 2],
    pub(super) chip: Option<request_chip::RequestChip>,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) timers: [Option<u64>; 2],
    pub(super) stage_number: Option<usize>,
    pub(super) banner: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct FolderStatsInput {
    pub(super) screen: PanelScreen,
    pub(super) selection: PanelSelection,
    pub(super) session: SelectMusicSessionView,
    pub(super) names: [usize; 2],
    pub(super) sort_mode: WheelSortMode,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
}

/// One side of the pane under the chart panels.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PaneScoresInput {
    pub(super) presentation: u64,
    pub(super) online_active: bool,
    pub(super) show_ex_score: bool,
    pub(super) chart_matches: bool,
    pub(super) within_loading_grace: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct ChartPanelsInput {
    pub(super) screen: PanelScreen,
    pub(super) selection: PanelSelection,
    pub(super) session: SelectMusicSessionView,
    pub(super) presentation: crate::views::SelectMusicPresentationPolicyView,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) random_bpm_cycle: Option<u32>,
    pub(super) step_artist_cycle: usize,
    pub(super) displayed_charts: [Option<(usize, usize)>; 2],
    pub(super) graphs: [usize; 2],
    pub(super) markers: [bool; 2],
    pub(super) pattern_info: [bool; 2],
    pub(super) allow_gs_fetch: bool,
    pub(super) scores: [PaneScoresInput; 2],
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct WheelInput {
    pub(super) screen: PanelScreen,
    pub(super) selection: PanelSelection,
    pub(super) session: SelectMusicSessionView,
    pub(super) presentation: crate::views::SelectMusicPresentationPolicyView,
    pub(super) policy: crate::views::SelectMusicWheelPolicyView,
    pub(super) song_select_bg_mode: deadsync_config::theme::SelectMusicSongSelectBgMode,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) chart_cache: (usize, &'static str, usize),
    pub(super) selected_steps: [usize; 2],
    pub(super) offset_from_selection: f32,
    pub(super) sort_mode: WheelSortMode,
    pub(super) runtime_revision: u64,
    pub(super) item_bg_revision: u64,
    pub(super) expanded: [usize; 2],
    pub(super) new_packs: usize,
}

/// The parts of this screen that mostly stand still. Each is composed again only
/// when its input changes.
#[derive(Default)]
pub(super) struct SelectMusicPanels {
    pub(super) header: Panel<HeaderInput, (SelectMusicProfileView, Arc<str>)>,
    pub(super) folder_stats: Panel<FolderStatsInput, (SelectMusicProfileView, Option<Arc<SongData>>)>,
    pub(super) charts: Panel<ChartPanelsInput, ChartPanelsHold, usize>,
    pub(super) wheel: Panel<WheelInput, WheelHold, music_wheel::Pulse>,
}

pub(super) type ChartPanelsHold = (
    Option<Arc<SongData>>,
    [Option<DisplayedChart>; 2],
    [Option<Arc<[MeshVertex]>>; 2],
);
pub(super) type WheelHold = ([Option<Arc<SongData>>; 2], [Option<Arc<str>>; 2]);


mod chart_panels;
mod chrome;
mod overlays;
mod panels;

pub(super) use self::chart_panels::*;
pub(super) use self::chrome::*;
pub(super) use self::overlays::*;
pub(super) use self::panels::*;
pub use self::overlays::{get_actors, push_select_music_overlays};
pub use self::panels::push_actors;
