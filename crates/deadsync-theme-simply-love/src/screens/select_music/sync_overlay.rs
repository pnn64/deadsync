use deadlib_present::actors::Actor;
use deadlib_render_core::MeshVertex;
use deadsync_config::null_or_die::GraphOrigin;
use deadsync_config::theme::SyncGraphMode;
use null_or_die::GraphOrientation;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NullOrDieOverlayPhase {
    Running,
    Ready,
    Failed,
    AnalysisUnavailable,
}

pub(super) struct NullOrDieOverlayData {
    pub(super) simfile_path: PathBuf,
    pub(super) song_title: String,
    pub(super) chart_label: String,
    pub(super) kernel_target: crate::SimplyLoveSyncKernelTarget,
    pub(super) kernel_type: crate::SimplyLoveSyncKernel,
    pub(super) graph_mode: SyncGraphMode,
    pub(super) graph_orientation: GraphOrientation,
    pub(super) graph_origin: GraphOrigin,
    pub(super) confidence_threshold: f64,
    pub(super) cols: usize,
    pub(super) freq_rows: usize,
    pub(super) total_beats: usize,
    pub(super) digest_rows: usize,
    pub(super) times_ms: Vec<f64>,
    pub(super) freq_domain: Vec<f64>,
    pub(super) beat_digest: Vec<f64>,
    pub(super) digest_col_sums: Vec<f64>,
    pub(super) post_rows: usize,
    pub(super) post_kernel: Vec<f64>,
    pub(super) convolution: Vec<f64>,
    pub(super) curve_mesh: Option<Arc<Vec<MeshVertex>>>,
    pub(super) edge_discard: usize,
    pub(super) beats_processed: usize,
    pub(super) preview_bias_ms: Option<f64>,
    pub(super) final_bias_ms: Option<f64>,
    pub(super) final_confidence: Option<f64>,
    pub(super) result_cached: bool,
    pub(super) phase: NullOrDieOverlayPhase,
    pub(super) phase_changed_at: Instant,
    pub(super) error_text: Option<String>,
    pub(super) manual_delta_seconds: f32,
    pub(super) nav_held_dir: Option<i8>,
    pub(super) nav_held_since: Option<Instant>,
    pub(super) nav_last_tick_at: Option<Instant>,
    pub(super) nav_last_sfx_at: Option<Instant>,
    pub(super) confirm_selection: Option<ConfirmAction>,
    /// Game-thread-owned, one-entry review-tree cache. The first non-running
    /// frame warms it; worker/input mutations, color, font, or viewport changes
    /// replace it, and closing the overlay drops it. Its fixed bound needs no
    /// eviction policy or instrumentation.
    pub(super) presentation_revision: u64,
    pub(super) presentation: RefCell<Option<NullOrDiePresentation>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NullOrDiePresentationKey {
    pub(super) revision: u64,
    pub(super) active_color_index: i32,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) screen_width_bits: u32,
    pub(super) screen_height_bits: u32,
}

pub(super) struct NullOrDiePresentation {
    pub(super) key: NullOrDiePresentationKey,
    pub(super) children: Arc<[Actor]>,
}

impl NullOrDieOverlayData {
    #[inline(always)]
    pub(super) fn invalidate_presentation(&mut self) {
        self.presentation_revision = self.presentation_revision.wrapping_add(1);
        self.presentation.get_mut().take();
    }
}

pub(super) enum ManualSyncTarget {
    Pack {
        pack_name: String,
        simfile_paths: Vec<PathBuf>,
    },
}

pub(super) struct ManualSyncOverlayData {
    pub(super) target: ManualSyncTarget,
    pub(super) delta_seconds: f32,
    pub(super) yes_selected: bool,
}

pub(super) enum SyncOverlayState {
    Hidden,
    NullOrDie(Box<NullOrDieOverlayData>),
    Manual(ManualSyncOverlayData),
}


mod analysis;
mod input;
mod render;

pub(super) use self::analysis::*;
pub(super) use self::input::*;
pub(super) use self::render::*;
pub use self::input::apply_sync_analysis_events;
