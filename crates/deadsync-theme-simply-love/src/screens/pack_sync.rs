use crate::act;
use crate::color;
use crate::fonts::machine_font_key;
use crate::i18n::{tr, tr_fmt};
use crate::screens::components::shared::loading_bar;
use crate::screens::input as screen_input;
use deadlib_present::actors::{Actor, TextContent};
use deadlib_present::space::{screen_center_x, screen_center_y, widescale};
use deadsync_chart::ChartData;
use deadsync_chart::SongData;
use deadsync_config::theme::MachineFont;
use deadsync_input::{InputEvent, VirtualAction};
use deadsync_simfile::sync_offset::{SongOffsetSyncChange, quantize_sync_offset_seconds};
use deadsync_theme::FontRole;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const OVERLAY_Z: i16 = 1496;
const VIEW_ROWS_RUNNING: usize = 7;
const VIEW_ROWS_REVIEW: usize = 5;
const ROW_STEP: f32 = 43.0;
pub struct TargetSpec {
    pub song: Arc<SongData>,
    pub simfile_path: PathBuf,
    pub song_title: String,
    pub chart_label: String,
    pub chart_ix: usize,
}

/// Choose one chart with note data per song. Prefer the session's style and
/// difficulty, but allow packs authored for another style to be measured.
pub(crate) fn target_for_song(
    song: &Arc<SongData>,
    preferred_chart_type: &str,
    preferred_difficulty_index: usize,
) -> Option<TargetSpec> {
    let chart_type = song
        .charts
        .iter()
        .find(|chart| {
            chart.has_note_data && chart.chart_type.eq_ignore_ascii_case(preferred_chart_type)
        })
        .or_else(|| song.charts.iter().find(|chart| chart.has_note_data))?
        .chart_type
        .as_str();
    let chart_ix = song
        .best_steps_index(chart_type, preferred_difficulty_index)
        .and_then(|steps_index| {
            let standard = song.standard_chart_indices(chart_type);
            let edits = song.edit_chart_indices_sorted(chart_type);
            deadsync_chart::song::chart_ix_for_steps_index(&standard, steps_index, &edits)
        })
        .filter(|&index| song.charts[index].has_note_data)
        .or_else(|| {
            song.charts.iter().position(|chart| {
                chart.has_note_data && chart.chart_type.eq_ignore_ascii_case(chart_type)
            })
        })?;
    let chart = &song.charts[chart_ix];
    Some(TargetSpec {
        song: Arc::clone(song),
        simfile_path: song.simfile_path.clone(),
        song_title: song.display_full_title(false),
        chart_label: chart_label(chart),
        chart_ix,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavigationPolicy {
    pub only_dedicated_menu_buttons: bool,
    pub three_key_navigation: bool,
}

impl NavigationPolicy {
    #[inline(always)]
    const fn dedicated_three_key(self) -> bool {
        self.only_dedicated_menu_buttons && self.three_key_navigation
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowPhase {
    Pending,
    Running,
    Ready,
    Failed,
    AlreadyApplied,
    Saved,
    ReadOnly,
    SaveFailed,
    CacheRefreshFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowDisposition {
    Pending,
    Running,
    Eligible,
    BelowThreshold,
    NoChange,
    Failed,
    AlreadyApplied,
    Saved,
    ReadOnly,
    SaveFailed,
    CacheRefreshFailed,
}

struct RowState {
    simfile_path: PathBuf,
    text: RowText,
    total_beats: usize,
    beats_processed: usize,
    final_bias_ms: Option<f64>,
    final_confidence: Option<f64>,
    cached: bool,
    phase: RowPhase,
    error_text: Option<String>,
}

struct RowText {
    title: TextContent,
    chart: TextContent,
    bar: TextContent,
    result: TextContent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OverlayPhase {
    Running,
    Review,
    Saving,
    Result,
}

pub struct OverlayStateData {
    rows: Vec<RowState>,
    summary: Summary,
    text: OverlayText,
    scroll_index: usize,
    auto_follow: bool,
    yes_selected: bool,
    phase: OverlayPhase,
    min_confidence: f64,
    owner: crate::SimplyLoveSyncOwner,
    current_row: Option<usize>,
    menu_lr_chord: screen_input::MenuLrChordTracker,
    nav_hold: Option<NavHold>,
    presentation_revision: u64,
    presentation: RefCell<Option<PackSyncPresentation>>,
}

struct NavHold {
    action: VirtualAction,
    delta: isize,
    held_for: Duration,
    next_repeat_at: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PackSyncPresentationKey {
    revision: u64,
    active_color_index: i32,
    machine_font: MachineFont,
    screen_width_bits: u32,
    screen_height_bits: u32,
}

struct PackSyncPresentation {
    key: PackSyncPresentationKey,
    children: Arc<[Actor]>,
}

impl OverlayStateData {
    #[inline(always)]
    fn invalidate_presentation(&mut self) {
        self.presentation_revision = self.presentation_revision.wrapping_add(1);
    }
}

struct OverlayText {
    pack_name: TextContent,
    title: TextContent,
    counts: TextContent,
    pagination: Option<TextContent>,
    song_column: TextContent,
    progress_column: TextContent,
    result_column: TextContent,
    prompt: TextContent,
    yes_option: TextContent,
    no_option: TextContent,
    help: TextContent,
}

pub enum OverlayState {
    Hidden,
    Visible(Box<OverlayStateData>),
}

#[derive(Clone, Copy, Debug, Default)]
struct Summary {
    analyzed: usize,
    total: usize,
    cached: usize,
    eligible: usize,
    below_threshold: usize,
    no_change: usize,
    failed: usize,
    already_applied: usize,
    saved: usize,
    read_only: usize,
    save_failed: usize,
    cache_refresh_failed: usize,
}

pub fn chart_label(chart: &ChartData) -> String {
    if chart.difficulty.eq_ignore_ascii_case("edit") && !chart.description.trim().is_empty() {
        format!("{} ({})", chart.difficulty, chart.description)
    } else {
        chart.difficulty.clone()
    }
}

fn confidence_threshold_percent(min_confidence: f64) -> u32 {
    (min_confidence.clamp(0.0, 1.0) * 100.0).round() as u32
}

#[inline(always)]
fn confidence_percent(confidence: Option<f64>) -> u32 {
    (confidence.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0).round() as u32
}

#[inline]
fn retained_text(args: std::fmt::Arguments<'_>) -> TextContent {
    TextContent::inline_format(args)
        .unwrap_or_else(|| TextContent::Shared(Arc::from(args.to_string())))
}

#[inline]
fn retained_str(value: &str) -> TextContent {
    TextContent::inline_str(value).unwrap_or_else(|| TextContent::Shared(Arc::from(value)))
}

fn retained_arc(value: Arc<str>) -> TextContent {
    TextContent::inline_str(value.as_ref()).unwrap_or(TextContent::Shared(value))
}

fn localized(key: &str) -> TextContent {
    retained_arc(tr("PackSync", key))
}

fn overlay_title(phase: OverlayPhase, summary: Summary) -> TextContent {
    localized(match phase {
        OverlayPhase::Running => "SyncingPackTitle",
        OverlayPhase::Review if summary.eligible > 0 => "ReviewTitle",
        OverlayPhase::Review => "CompleteTitle",
        OverlayPhase::Saving => "SavingTitle",
        OverlayPhase::Result if save_needs_attention(summary) => "SaveIncompleteTitle",
        OverlayPhase::Result => "SaveCompleteTitle",
    })
}

fn counts_text(summary: Summary, min_confidence: f64, phase: OverlayPhase) -> TextContent {
    if phase == OverlayPhase::Result {
        return retained_arc(tr_fmt(
            "PackSync",
            "SaveCountsFormat",
            &[
                ("saved", &written_save_count(summary).to_string()),
                ("readonly", &summary.read_only.to_string()),
                ("failed", &summary.save_failed.to_string()),
                ("refresh", &summary.cache_refresh_failed.to_string()),
            ],
        ));
    }
    retained_arc(tr_fmt(
        "PackSync",
        "CountsFormat",
        &[
            ("processed", &summary.analyzed.to_string()),
            ("total", &summary.total.to_string()),
            ("cached", &summary.cached.to_string()),
            ("ready", &summary.eligible.to_string()),
            ("below", &summary.below_threshold.to_string()),
            (
                "threshold",
                &confidence_threshold_percent(min_confidence).to_string(),
            ),
            ("nochange", &summary.no_change.to_string()),
            ("failed", &summary.failed.to_string()),
            ("applied", &summary.already_applied.to_string()),
        ],
    ))
}

#[inline(always)]
const fn retryable_save_count(summary: Summary) -> usize {
    summary.read_only.saturating_add(summary.save_failed)
}

#[inline(always)]
const fn written_save_count(summary: Summary) -> usize {
    summary.saved.saturating_add(summary.cache_refresh_failed)
}

#[inline(always)]
const fn save_needs_attention(summary: Summary) -> bool {
    retryable_save_count(summary) > 0 || summary.cache_refresh_failed > 0
}

fn pagination_text(total: usize, start: usize, view_rows: usize) -> Option<TextContent> {
    (total > view_rows).then(|| {
        retained_arc(tr_fmt(
            "PackSync",
            "RowsPaginationFormat",
            &[
                ("start", &(start + 1).to_string()),
                ("end", &(start + view_rows).min(total).to_string()),
                ("total", &total.to_string()),
            ],
        ))
    })
}

fn prompt_text(summary: Summary, min_confidence: f64) -> TextContent {
    let min_conf_pct = confidence_threshold_percent(min_confidence);
    let text = if summary.eligible == 0 {
        tr_fmt(
            "PackSync",
            "NothingToSaveMessage",
            &[
                ("below", &summary.below_threshold.to_string()),
                ("threshold", &min_conf_pct.to_string()),
                ("nochange", &summary.no_change.to_string()),
                ("failed", &summary.failed.to_string()),
                ("applied", &summary.already_applied.to_string()),
            ],
        )
    } else {
        tr_fmt(
            "PackSync",
            "SaveConfirmFormat",
            &[
                ("count", &summary.eligible.to_string()),
                ("below", &summary.below_threshold.to_string()),
                ("threshold", &min_conf_pct.to_string()),
                ("nochange", &summary.no_change.to_string()),
                ("failed", &summary.failed.to_string()),
                ("applied", &summary.already_applied.to_string()),
            ],
        )
    };
    retained_arc(text)
}

fn overlay_help(phase: OverlayPhase, can_save: bool) -> TextContent {
    localized(match (phase, can_save) {
        (OverlayPhase::Running, _) => "HelpTextRunning",
        (OverlayPhase::Review, true) => "HelpTextReview",
        (OverlayPhase::Review, false) => "HelpTextComplete",
        (OverlayPhase::Saving, _) => "HelpTextSaving",
        (OverlayPhase::Result, true) => "HelpTextResultRetry",
        (OverlayPhase::Result, false) => "HelpTextResultClose",
    })
}

fn result_prompt_text(summary: Summary) -> TextContent {
    retained_arc(tr_fmt(
        "PackSync",
        if retryable_save_count(summary) > 0 {
            "SaveResultRetryMessage"
        } else if summary.cache_refresh_failed > 0 {
            "SaveResultRefreshMessage"
        } else {
            "SaveResultCompleteMessage"
        },
        &[
            ("saved", &written_save_count(summary).to_string()),
            ("readonly", &summary.read_only.to_string()),
            ("failed", &summary.save_failed.to_string()),
            ("refresh", &summary.cache_refresh_failed.to_string()),
        ],
    ))
}

fn build_overlay_text(
    pack_name: &str,
    summary: Summary,
    min_confidence: f64,
    phase: OverlayPhase,
    scroll_index: usize,
) -> OverlayText {
    let can_save = summary.eligible > 0;
    OverlayText {
        pack_name: retained_str(pack_name),
        title: overlay_title(phase, summary),
        counts: counts_text(summary, min_confidence, phase),
        pagination: pagination_text(summary.total, scroll_index, view_rows_for_phase(phase)),
        song_column: localized("SongColumnHeader"),
        progress_column: localized("ProgressColumnHeader"),
        result_column: localized("ResultColumnHeader"),
        prompt: match phase {
            OverlayPhase::Review => prompt_text(summary, min_confidence),
            OverlayPhase::Saving => localized("SavingMessage"),
            OverlayPhase::Result => result_prompt_text(summary),
            OverlayPhase::Running => TextContent::Static(""),
        },
        yes_option: localized("YesOption"),
        no_option: localized("NoOption"),
        help: overlay_help(
            phase,
            if phase == OverlayPhase::Result {
                retryable_save_count(summary) > 0
            } else {
                can_save
            },
        ),
    }
}

fn refresh_counts_text(overlay: &mut OverlayStateData) {
    overlay.text.counts = counts_text(overlay.summary, overlay.min_confidence, overlay.phase);
}

fn refresh_phase_text(overlay: &mut OverlayStateData) {
    let can_save = can_save(overlay);
    overlay.text.title = overlay_title(overlay.phase, overlay.summary);
    overlay.text.help = overlay_help(
        overlay.phase,
        if overlay.phase == OverlayPhase::Result {
            retryable_save_count(overlay.summary) > 0
        } else {
            can_save
        },
    );
    overlay.text.prompt = match overlay.phase {
        OverlayPhase::Review => prompt_text(overlay.summary, overlay.min_confidence),
        OverlayPhase::Saving => localized("SavingMessage"),
        OverlayPhase::Result => result_prompt_text(overlay.summary),
        OverlayPhase::Running => TextContent::Static(""),
    };
    refresh_counts_text(overlay);
}

fn refresh_pagination_text(overlay: &mut OverlayStateData) {
    overlay.text.pagination = pagination_text(
        overlay.summary.total,
        overlay.scroll_index,
        view_rows(overlay),
    );
}


mod input;
mod render;
#[cfg(test)]
mod tests;

pub use input::{apply_event, begin, handle_input, hide, poll, update};
pub(crate) use input::settled_simfiles;
use input::{can_save, progress, row_disposition, scroll_limit, view_rows, view_rows_for_phase};
#[cfg(test)]
use input::{prepare_save, refresh_row_text, result_text, review_choice_delta, row_delta_seconds};
pub use render::push_overlay;
#[cfg(test)]
use render::push_overlay_unreserved;
