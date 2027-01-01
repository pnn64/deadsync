use super::{DisplayedChart, State, WheelSortMode, focused_song};
use crate::screens::components::select_music::{music_wheel, request_chip};
use crate::screens::components::shared::gs_scorebox;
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
    pub(super) step_artist_cycle: [Option<usize>; 2],
    pub(super) displayed_charts: [Option<(usize, usize)>; 2],
    pub(super) graphs: [usize; 2],
    pub(super) markers: [bool; 2],
    pub(super) pattern_info: [bool; 2],
    pub(super) allow_gs_fetch: bool,
    pub(super) scores: [PaneScoresInput; 2],
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct StepsPanelInput {
    pub(super) screen: PanelScreen,
    pub(super) selection: PanelSelection,
    pub(super) play_style: deadsync_profile::PlayStyle,
    pub(super) difficulty_color_scheme: deadsync_theme::color::DifficultyColorScheme,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) chart_cache: (usize, &'static str, usize),
    pub(super) selected_steps: [usize; 2],
    pub(super) selected_is_favorite: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct WheelSlotsInput {
    pub(super) screen: PanelScreen,
    pub(super) selection: PanelSelection,
    pub(super) presentation: crate::views::SelectMusicPresentationPolicyView,
    pub(super) policy: crate::views::SelectMusicWheelPolicyView,
    pub(super) song_select_bg_mode: deadsync_config::theme::SelectMusicSongSelectBgMode,
    pub(super) bg_registry_generation: Option<u64>,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) visible_slots: u32,
    pub(super) sort_mode: WheelSortMode,
    pub(super) runtime_revision: u64,
    pub(super) item_bg_revision: u64,
    pub(super) expanded: [usize; 2],
    pub(super) new_packs: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ScoreboxSlotInput {
    pub(super) plan_revision: u64,
    pub(super) pane_index: usize,
    pub(super) center_x_bits: u32,
    pub(super) center_y_bits: u32,
    pub(super) zoom_bits: u32,
    pub(super) z_boost: i16,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct ScoreboxesInput {
    pub(super) screen: PanelScreen,
    pub(super) registry_generation: u64,
    pub(super) slots: [Option<ScoreboxSlotInput>; 2],
}

#[derive(Default)]
pub(super) struct CdTitleDimsCache {
    asset_revision: u64,
    registry_generation: u64,
    key: Option<Arc<str>>,
    /// `(unscaled_zoom, total_frames)` when the texture is present and sized.
    resolved: Option<(f32, u32)>,
}

impl CdTitleDimsCache {
    pub(super) fn resolve(
        &mut self,
        asset_manager: &dyn deadlib_assets::AssetView,
        asset_revision: u64,
        cdtitle_key: &Arc<str>,
    ) -> Option<(f32, u32)> {
        let registry_generation = deadlib_assets::texture_registry_generation();
        if self.asset_revision == asset_revision
            && self.registry_generation == registry_generation
            && self
                .key
                .as_ref()
                .is_some_and(|cached| Arc::ptr_eq(cached, cdtitle_key))
        {
            return self.resolved;
        }
        let resolved = if asset_manager.has_texture_key(cdtitle_key)
            && let Some(tex) = deadlib_assets::texture_dims(cdtitle_key)
        {
            let (cols, rows) = deadlib_assets::sprite_sheet_dims(cdtitle_key);
            let cols = cols.max(1);
            let rows = rows.max(1);
            let frame_w = (tex.w.max(1) as f32) / cols as f32;
            let frame_h = (tex.h.max(1) as f32) / rows as f32;
            let dim1 = frame_w.max(frame_h);
            let dim2 = frame_w.min(frame_h).max(1.0);
            let ratio = (dim1 / dim2).max(super::CDTITLE_RATIO_MIN);
            let to_scale = dim1.max(1.0);
            let unscaled_zoom = (super::CDTITLE_ZOOM_BASE / to_scale) * ratio;
            let total_frames = cols.saturating_mul(rows).max(1);
            Some((unscaled_zoom, total_frames))
        } else {
            None
        };
        self.asset_revision = asset_revision;
        self.registry_generation = registry_generation;
        self.key = Some(Arc::clone(cdtitle_key));
        self.resolved = resolved;
        resolved
    }
}

/// The parts of this screen that mostly stand still. Each is composed again only
/// when its input changes.
#[derive(Default)]
pub(super) struct SelectMusicPanels {
    pub(super) header: Panel<HeaderInput, (SelectMusicProfileView, Arc<str>)>,
    pub(super) cdtitle_dims: CdTitleDimsCache,
    pub(super) folder_stats: Panel<FolderStatsInput, (SelectMusicProfileView, Option<Arc<SongData>>)>,
    pub(super) charts: Panel<ChartPanelsInput, ChartPanelsHold, usize>,
    pub(super) steps: Panel<StepsPanelInput, StepsPanelHold, music_wheel::Pulse>,
    pub(super) wheel_slots: Panel<WheelSlotsInput, WheelSlotsHold, music_wheel::Pulse>,
    pub(super) scorebox_plans: [gs_scorebox::SelectMusicScoreboxPlan; 2],
    pub(super) scoreboxes: Panel<ScoreboxesInput>,
}

pub(super) type ChartPanelsHold = (
    Option<Arc<SongData>>,
    [Option<DisplayedChart>; 2],
    [Option<Arc<[MeshVertex]>>; 2],
);
pub(super) type StepsPanelHold = [Option<Arc<SongData>>; 2];
pub(super) type WheelSlotsHold = (Option<Arc<SongData>>, [Option<Arc<str>>; 2]);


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
