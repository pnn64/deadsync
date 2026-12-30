mod actions;
mod input;
mod render;
#[cfg(test)]
mod tests;

pub use actions::{apply_import_events, apply_local_profile_event, update};
pub use input::{handle_input, handle_raw_key_event, handle_text, in_transition, out_transition};
pub use render::{get_actors, push_actors};

use actions::*;
use render::*;

use crate::act;
use crate::color;
use crate::fonts::machine_font_key;
use crate::i18n::{tr, tr_fmt};
use crate::screens::Screen;
use crate::screens::components::shared::loading_bar;
use crate::screens::components::shared::screen_bar::{
    self, ScreenBarPosition, ScreenBarTitlePlacement,
};
use crate::screens::components::shared::transitions;
use crate::screens::components::shared::visual_style_bg;
use crate::screens::input as screen_input;
use crate::views::{LocalProfileView, ManageLocalProfilesView};
use crate::{SimplyLoveEffect as ThemeEffect, SimplyLoveInputResult as ThemeInputResult};
use deadlib_assets::AssetView;
use deadlib_platform::input::KeyCode;
use deadlib_platform::input::RawKeyboardEvent;
use deadlib_present::actors::{Actor, TextContent};
use deadlib_present::space::{screen_height, screen_width};
use deadsync_input::{InputEvent, VirtualAction};
use deadsync_profile::PlayerSide;
use deadsync_profile::favorites_view::unicode_case_insensitive_cmp;
use deadsync_theme::FontRole;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/* ---------------------------- transitions ---------------------------- */
const TRANSITION_IN_DURATION: f32 = 0.4;
const TRANSITION_OUT_DURATION: f32 = 0.4;

/* -------------------------- hold-to-scroll timing ------------------------- */
const NAV_INITIAL_HOLD_DELAY: Duration = Duration::from_millis(300);
const NAV_REPEAT_SCROLL_INTERVAL: Duration = Duration::from_millis(50);

/* --------------------------------- layout -------------------------------- */
/// Bars in `screen_bar.rs` use 32.0 px height.
const BAR_H: f32 = 32.0;
/// Screen-space margins (pixels, not scaled)
const LEFT_MARGIN_PX: f32 = 33.0;
const RIGHT_MARGIN_PX: f32 = 25.0;
const FIRST_ROW_TOP_MARGIN_PX: f32 = 18.0;
const BOTTOM_MARGIN_PX: f32 = 0.0;

const VISIBLE_ROWS: usize = 10;
const ROW_H: f32 = 33.0;
const ROW_GAP: f32 = 2.5;
const LIST_W: f32 = 509.0;
const SEP_W: f32 = 2.5;
const DESC_W: f32 = 292.0;
const DESC_H: f32 = (VISIBLE_ROWS as f32) * ROW_H + ((VISIBLE_ROWS - 1) as f32) * ROW_GAP;

const HEART_LEFT_PAD: f32 = 13.0;
const TEXT_LEFT_PAD: f32 = 40.66;
const ITEM_TEXT_ZOOM: f32 = 0.88;
const HEART_ZOOM: f32 = 0.026;

const DESC_TITLE_TOP_PAD_PX: f32 = 9.75;
const DESC_TITLE_SIDE_PAD_PX: f32 = 7.5;
const DESC_BULLET_TOP_PAD_PX: f32 = 23.25;
const DESC_BULLET_SIDE_PAD_PX: f32 = 7.5;
const DESC_BULLET_INDENT_PX: f32 = 10.0;
const DESC_TITLE_ZOOM: f32 = 1.0;
const DESC_BODY_ZOOM: f32 = 1.0;

const NAME_MAX_LEN: usize = 32;
/// Simply Love's `ScreenMiniMenuContext` uses a 240 px container, 28 px row
/// spacing, and 236x24 px row frames.
const PROFILE_MENU_W: f32 = 240.0;
const PROFILE_MENU_HEADER_H: f32 = 28.0;
const PROFILE_MENU_ITEM_H: f32 = 28.0;
const PROFILE_MENU_ROW_H: f32 = 24.0;
const PROFILE_MENU_BORDER: f32 = 2.0;

#[derive(Clone, Debug)]
enum RowKind {
    CreateNew,
    ImportItg,
    Profile { id: String, display_name: String },
    Exit,
}

#[derive(Clone, Debug)]
struct Row {
    kind: RowKind,
    presentation: RowPresentation,
}

/// Actor-ready text compiled with the shell-owned profile/default snapshot.
/// Rows own it for the screen lifetime and replace it only when that snapshot
/// changes; stable frames clone bounded `Arc` handles without localization,
/// formatting, temporary strings, cache misses, or maintenance.
#[derive(Clone, Debug)]
struct RowPresentation {
    label: Arc<str>,
    indicator: Option<Arc<str>>,
    help_title: Arc<str>,
    help_bullets: Arc<str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavDirection {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavWrap {
    Wrap,
    Clamp,
}

#[derive(Clone, Debug)]
struct NameEntryState {
    mode: NameEntryMode,
    value: String,
    presentation: NameEntryPresentation,
    error: Option<Arc<str>>,
    blink_t: f32,
}

#[derive(Clone, Debug)]
struct NameEntryPresentation {
    cursor_on: Arc<str>,
    cursor_off: Arc<str>,
}

impl NameEntryPresentation {
    fn new(value: &str) -> Self {
        if value.chars().count() >= NAME_MAX_LEN {
            let text = Arc::from(value);
            return Self {
                cursor_on: Arc::clone(&text),
                cursor_off: text,
            };
        }
        let mut cursor_on = String::with_capacity(value.len() + 1);
        cursor_on.push_str(value);
        cursor_on.push('_');
        let mut cursor_off = String::with_capacity(value.len() + 1);
        cursor_off.push_str(value);
        cursor_off.push(' ');
        Self {
            cursor_on: Arc::from(cursor_on),
            cursor_off: Arc::from(cursor_off),
        }
    }

    fn sync(&mut self, value: &str) {
        *self = Self::new(value);
    }

    fn text(&self, blink_t: f32) -> &Arc<str> {
        if blink_t < 0.5 {
            &self.cursor_on
        } else {
            &self.cursor_off
        }
    }
}

#[derive(Clone, Debug)]
enum NameEntryMode {
    Create,
    Rename { id: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProfileMenuAction {
    SetP1,
    SetP2,
    LinkArrowCloud,
    LinkGrooveStats,
    Rename,
    Delete,
    GoBack,
}

fn profile_menu_action_label(action: ProfileMenuAction) -> Arc<str> {
    match action {
        ProfileMenuAction::SetP1 => tr("Profiles", "SetP1"),
        ProfileMenuAction::SetP2 => tr("Profiles", "SetP2"),
        ProfileMenuAction::LinkArrowCloud => tr("Profiles", "LinkArrowCloud"),
        ProfileMenuAction::LinkGrooveStats => tr("Profiles", "LinkGrooveStats"),
        ProfileMenuAction::Rename => tr("Profiles", "Rename"),
        ProfileMenuAction::Delete => tr("Profiles", "Delete"),
        ProfileMenuAction::GoBack => tr("Profiles", "GoBack"),
    }
}

const PROFILE_MENU_ACTIONS: [ProfileMenuAction; 7] = [
    ProfileMenuAction::SetP1,
    ProfileMenuAction::SetP2,
    ProfileMenuAction::LinkArrowCloud,
    ProfileMenuAction::LinkGrooveStats,
    ProfileMenuAction::Rename,
    ProfileMenuAction::Delete,
    ProfileMenuAction::GoBack,
];

#[derive(Clone, Debug)]
struct ProfileMenuState {
    id: String,
    display_name: String,
    selected_action: usize,
}

#[derive(Clone, Debug)]
struct DeleteConfirmState {
    id: String,
    display_name: String,
    error: Option<Arc<str>>,
}

/// Modal listing `ITGmania` profiles found on disk, for the user to pick one to
/// import. A trailing synthetic "Browse for game directory…" row (selectable
/// index `candidates.len()`) lets the user point at a portable install.
struct ImportPickerState {
    candidates: Vec<crate::SimplyLoveItgProfileCandidate>,
    /// Actor-ready names kept index-aligned with `candidates` by
    /// `sync_candidate_labels` after every candidate-list mutation.
    candidate_labels: Vec<Arc<str>>,
    selected: usize,
    /// Transient notice shown under the list (e.g. after a browse found nothing).
    info: Option<Arc<str>>,
    presentation: ImportPickerPresentation,
    /// Render-owned, picker-lifetime measurements. The first visible frame
    /// warms this once; stable frames do no font lookup, allocation, eviction,
    /// or destruction work. The picker is game-thread owned and bounded to five
    /// scalar widths, so the worst miss is five short label measurements.
    metrics: OnceLock<ImportPickerMetrics>,
}

impl ImportPickerState {
    fn new(candidates: Vec<crate::SimplyLoveItgProfileCandidate>) -> Self {
        let candidate_labels = candidates
            .iter()
            .map(|candidate| Arc::from(candidate.display_name.as_str()))
            .collect();
        Self {
            candidates,
            candidate_labels,
            selected: 0,
            info: None,
            presentation: ImportPickerPresentation::new(),
            metrics: OnceLock::new(),
        }
    }

    fn sync_candidate_labels(&mut self) {
        self.candidate_labels.clear();
        self.candidate_labels.extend(
            self.candidates
                .iter()
                .map(|candidate| Arc::from(candidate.display_name.as_str())),
        );
    }

    /// The index of the synthetic "Browse…" row.
    const fn browse_index(&self) -> usize {
        self.candidates.len()
    }

    /// `true` when the "Browse…" row is currently selected.
    const fn browse_selected(&self) -> bool {
        self.selected == self.browse_index()
    }

    /// The existing-profile name if the candidate at `idx` is already imported.
    fn imported_as_at(&self, idx: usize) -> Option<&str> {
        self.candidates
            .get(idx)
            .and_then(|candidate| candidate.imported_as.as_deref())
    }
}

struct ImportPickerPresentation {
    title: Arc<str>,
    prompt: Arc<str>,
    browse: Arc<str>,
    empty: Arc<str>,
    tag: Arc<str>,
}

impl ImportPickerPresentation {
    fn new() -> Self {
        Self {
            title: tr("Profiles", "ImportPickTitle"),
            prompt: tr("Profiles", "ImportPickPrompt"),
            browse: tr("Profiles", "ImportBrowseButton"),
            empty: tr("Profiles", "ImportPickEmpty"),
            tag: Arc::from(format!("✔ {}", tr("Profiles", "ImportTagImported"))),
        }
    }
}

#[derive(Clone, Copy)]
struct ImportPickerMetrics {
    widest_label: f32,
    tag_w: f32,
    title_w: f32,
    footer_w: f32,
}

/// Theme-owned presentation state for a shell-owned import worker.
struct ImportJob {
    /// Latest `(done, total, song label)` reported by the worker, if any.
    progress: Option<(usize, usize, Arc<str>)>,
    /// `(instant, done)` captured at the first determinate progress tick, used
    /// as the baseline for the score-write rate and ETA estimate.
    save_anchor: Option<(Instant, usize)>,
    cancel_requested: bool,
}

/// Outcome of one import section, mapped to a status icon and color in the
/// two-column summary ledger.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SectionStatus {
    /// Brought over in full.
    Imported,
    /// Imported, but some items were skipped (e.g. scores for charts not in the
    /// library, or favorites whose song is missing).
    Partial,
    /// Nothing to import — not an error (e.g. no `ArrowCloud` key, no avatar).
    Skipped,
}

impl SectionStatus {
    /// The status glyph (proven to render in the menu font — see the evaluation
    /// submit footer).
    const fn icon(self) -> &'static str {
        match self {
            Self::Imported | Self::Partial => "✔",
            Self::Skipped => "⊘",
        }
    }

    /// Icon / status-text color: green when imported, amber when partial, gray
    /// when skipped.
    const fn rgba(self) -> [f32; 4] {
        match self {
            Self::Imported => [0.55, 0.92, 0.55, 1.0],
            Self::Partial => [0.96, 0.78, 0.36, 1.0],
            Self::Skipped => [0.62, 0.62, 0.62, 1.0],
        }
    }
}

/// One line in the import summary / message modal.
enum MessageLine {
    /// A centered line (sub-heading, notes, error/canceled body) with its color.
    Center { text: Arc<str>, rgba: [f32; 4] },
    /// A two-column ledger row: `label` on the left, a status icon + `status`
    /// text on the right.
    Row {
        label: Arc<str>,
        status: Arc<str>,
        kind: SectionStatus,
    },
}

impl MessageLine {
    /// A centered, full-white line (error/canceled bodies, sub-heading).
    fn plain(text: impl Into<Arc<str>>) -> Self {
        Self::Center {
            text: text.into(),
            rgba: [1.0, 1.0, 1.0, 1.0],
        }
    }

    /// A centered, dimmed line (secondary notes / caveats).
    fn note(text: impl Into<Arc<str>>) -> Self {
        Self::Center {
            text: text.into(),
            rgba: [0.78, 0.78, 0.78, 1.0],
        }
    }

    /// A two-column ledger row.
    fn row(label: impl Into<Arc<str>>, status: impl Into<Arc<str>>, kind: SectionStatus) -> Self {
        Self::Row {
            label: label.into(),
            status: status.into(),
            kind,
        }
    }
}

/// A simple centered message modal: an import summary, "none found", or an
/// error. Dismissed with Start/Back.
struct ImportMessageState {
    title: Arc<str>,
    lines: Vec<MessageLine>,
    /// Message-lifetime, render-owned measurements. It is populated on the
    /// first modal frame and never pruned; the message owns at most three
    /// scalar widths, so later frames have a bounded, allocation-free hit.
    metrics: OnceLock<ImportMessageMetrics>,
}

impl ImportMessageState {
    fn new(title: Arc<str>, lines: Vec<MessageLine>) -> Self {
        Self {
            title,
            lines,
            metrics: OnceLock::new(),
        }
    }
}

#[derive(Clone, Copy)]
struct ImportMessageMetrics {
    widest_label: f32,
    widest_status: f32,
    icon_w: f32,
}

pub struct State {
    pub selected: usize,
    prev_selected: usize,
    pub active_color_index: i32,
    bg: visual_style_bg::State,
    rows: Vec<Row>,
    dedicated_three_key_nav: bool,
    nav_key_held_direction: Option<NavDirection>,
    nav_key_held_since: Option<Instant>,
    nav_key_last_scrolled_at: Option<Instant>,
    name_entry: Option<NameEntryState>,
    profile_menu: Option<ProfileMenuState>,
    delete_confirm: Option<DeleteConfirmState>,
    import_picker: Option<ImportPickerState>,
    import_job: Option<ImportJob>,
    import_browse_pending: bool,
    import_message: Option<ImportMessageState>,
    pending_effects: Vec<ThemeEffect>,
    menu_lr_chord: screen_input::MenuLrChordTracker,
    menu_lr_undo: i8,
}

#[must_use]
pub fn init(view: ManageLocalProfilesView) -> State {
    let ManageLocalProfilesView {
        profiles,
        default_profile_ids,
        dedicated_three_key_nav,
    } = view;
    let rows = build_rows(profiles, &default_profile_ids);
    State {
        selected: 0,
        prev_selected: 0,
        active_color_index: color::DEFAULT_COLOR_INDEX,
        bg: visual_style_bg::State::new(),
        rows,
        dedicated_three_key_nav,
        nav_key_held_direction: None,
        nav_key_held_since: None,
        nav_key_last_scrolled_at: None,
        name_entry: None,
        profile_menu: None,
        delete_confirm: None,
        import_picker: None,
        import_job: None,
        import_browse_pending: false,
        import_message: None,
        pending_effects: Vec::new(),
        menu_lr_chord: screen_input::MenuLrChordTracker::default(),
        menu_lr_undo: 0,
    }
}

fn build_rows(
    profiles: Vec<LocalProfileView>,
    default_profile_ids: &[Option<String>; 2],
) -> Vec<Row> {
    let p1_id = default_profile_ids[0].as_deref();
    let p2_id = default_profile_ids[1].as_deref();
    let mut out = Vec::with_capacity(profiles.len() + 2);
    out.push(build_row(RowKind::CreateNew, p1_id, p2_id));
    out.push(build_row(RowKind::ImportItg, p1_id, p2_id));
    for p in profiles {
        out.push(build_row(
            RowKind::Profile {
                id: p.id,
                display_name: p.display_name,
            },
            p1_id,
            p2_id,
        ));
    }
    out.push(build_row(RowKind::Exit, p1_id, p2_id));
    out
}

pub fn sync_runtime_view(state: &mut State, view: ManageLocalProfilesView) {
    let ManageLocalProfilesView {
        profiles,
        default_profile_ids,
        dedicated_three_key_nav,
    } = view;
    state.rows = build_rows(profiles, &default_profile_ids);
    state.dedicated_three_key_nav = dedicated_three_key_nav;
    if state.rows.is_empty() {
        state.selected = 0;
        state.prev_selected = 0;
        return;
    }
    state.selected = state.selected.min(state.rows.len() - 1);
    state.prev_selected = state.prev_selected.min(state.rows.len() - 1);
}

