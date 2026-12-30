use crate::SimplyLoveEffect as ThemeEffect;
use crate::act;
use crate::color;
use crate::fonts::machine_font_key;
use crate::i18n;
use crate::i18n::{LookupKey, lookup_key};
use crate::screens::Screen;
use crate::screens::components::shared::density;
use crate::screens::gameplay as gameplay_screen;
use crate::views::PracticeRuntimeView;
use deadlib_platform::input::RawKeyboardEvent;
use deadlib_present::actors::{Actor, InlineText, SizeSpec};
use deadlib_present::space::{
    screen_center_x, screen_center_y, screen_height, screen_width, widescale,
};
use deadlib_render_core::{BlendMode, MeshVertex};
use deadsync_assets::gameplay_stage::{
    ActiveGameplayStage, PracticeEditorPresentation, PracticeLivePresentation, PracticeStagePresenter,
};
use deadsync_gameplay::practice::editor::{
    PracticeEditorConfig, PracticeEditorFeedback, PracticeEditorFlash, PracticeEditorSound,
};
use deadsync_gameplay::practice::{
    PracticeDestination, PracticeHost, PracticeMainMenuItem, PracticeMenuKind, PracticePlaybackUpdate,
    PracticeSession, PracticeViewRequest,
};
use deadsync_gameplay::{
    AutosyncMode, GameplayAudioSnapshot, GameplayTimingTickMode, ScrollEffects,
    spacing_multiplier_for_percent,
};
use deadsync_input::InputEvent;
use deadsync_input::practice::PracticeKeyEvent;
use deadsync_notefield::{TimingLabelStyle, TimingSegmentLabel as PracticeTimingLabel};
use deadsync_online::gameplay_lobby::GameplayLobbySession;
use deadsync_profile as profile_data;
use deadsync_rules::scroll::ScrollSpeedSetting;
use deadsync_rules::timing::{SpeedSegment, SpeedUnit, TimingSegments};
use deadsync_theme::FontRole;
use std::sync::Arc;

const MARKER_Z: f32 = 2985.0;
const EDIT_FIELD_CURSOR_TEX: &str = "practice/snap_display_icon_9x1 (doubleres).png";
const EDIT_FIELD_CURSOR_Z: f32 = MARKER_Z + 1.0;
const EDIT_MENU_ROW_HEIGHT: f32 = 32.0;
const EDIT_MENU_ROW_BG_HEIGHT: f32 = 30.0;
const EDIT_MENU_TITLE_X_OFFSET: f32 = 200.0;
const EDIT_MENU_TEXT_ZOOM: f32 = 1.0;
const EDIT_HELP_HEADER_ZOOM: f32 = 0.26;
const EDIT_HELP_MENU_Y: f32 = 150.0;
const EDIT_HELP_MISC_Y: f32 = 224.0;
const EDIT_FIELD_ZOOM_AT_480P: f32 = 0.5;
const EDIT_FIELD_HEIGHT_AT_480P: f32 = 360.0;
const EDIT_SNAP_CURSOR_ZOOM: f32 = 0.5;
const EDIT_INFO_VALUE_CHARS: usize = 28;
const EDIT_LINE_SOUND: &str = "assets/sounds/change.ogg";
const EDIT_MARKER_SOUND: &str = "assets/sounds/screen_edit_marker.ogg";
const EDIT_SNAP_SOUND: &str = "assets/sounds/screen_edit_snap.ogg";
const EDIT_INVALID_SOUND: &str = "assets/sounds/common_invalid.ogg";
const EDIT_SCROLL_SPEEDS: [f32; 7] = [1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0];
const FLASH_DURATION_SECS: f32 = 0.75;
const PRACTICE_DENSITY_Z: i16 = 2990;
const PRACTICE_DENSITY_LINE_Z: i16 = PRACTICE_DENSITY_Z + 1;
const PRACTICE_DENSITY_LINE_WIDTH: f32 = 2.0;

pub use deadsync_gameplay::practice::MusicStartSnap;

// PARITY[ITGmania NoteField]: Simply Love inherits these timing label
// colors, sides, and offsets from `_fallback/metrics.ini` `[NoteField]`.
const BPM_LABEL_STYLE: TimingLabelStyle = TimingLabelStyle {
    color: [1.0, 0.0, 0.0, 1.0],
    left_side: true,
    offset_x: 60.0,
};
const STOP_LABEL_STYLE: TimingLabelStyle = TimingLabelStyle {
    color: [0.8, 0.8, 0.0, 1.0],
    left_side: true,
    offset_x: 50.0,
};
const DELAY_LABEL_STYLE: TimingLabelStyle = TimingLabelStyle {
    color: [0.0, 0.8, 0.8, 1.0],
    left_side: true,
    offset_x: 120.0,
};
const WARP_LABEL_STYLE: TimingLabelStyle = TimingLabelStyle {
    color: [1.0, 0.0, 0.5, 1.0],
    left_side: false,
    offset_x: 90.0,
};
const TIME_SIG_LABEL_STYLE: TimingLabelStyle = TimingLabelStyle {
    color: [1.0, 0.55, 0.0, 1.0],
    left_side: true,
    offset_x: 30.0,
};
const SPEED_LABEL_STYLE: TimingLabelStyle = TimingLabelStyle {
    color: [0.5, 1.0, 1.0, 1.0],
    left_side: false,
    offset_x: 30.0,
};
const SCROLL_LABEL_STYLE: TimingLabelStyle = TimingLabelStyle {
    color: [0.3, 0.8, 1.0, 1.0],
    left_side: true,
    offset_x: 100.0,
};
const FAKE_LABEL_STYLE: TimingLabelStyle = TimingLabelStyle {
    color: [1.0, 1.0, 0.5, 1.0],
    left_side: true,
    offset_x: 90.0,
};

#[derive(Clone, Copy, Debug)]
enum MarkerPlacement {
    P1,
    P2,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PracticeDensityGeom {
    x: f32,
    y: f32,
    length: f32,
    thickness: f32,
}

/// Immutable Practice density graph owned by the game thread for the screen
/// lifetime. It is built once during Practice entry with an exact-size shared
/// vertex slice, then read without synchronization or mutation. Empty chart
/// density produces no mesh; there is no insertion, eviction, pruning, or
/// background work after warmup. The slice is freed on screen teardown, mesh
/// presence exposes the only useful hit/miss state, and each editing frame is
/// bounded to one shared-reference clone plus one position-line quad.
struct PracticeDensityGraph {
    mesh: Option<Arc<[MeshVertex]>>,
    geom: PracticeDensityGeom,
    duration: f32,
}

#[derive(Clone, Copy)]
struct EditInfoSource {
    cursor_beat: f32,
    current_second: f32,
    selection_anchor: Option<f32>,
    selection_end: Option<f32>,
    snap_index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EditInfoKey {
    cursor_beat: u32,
    current_second: u32,
    selection_anchor: Option<u32>,
    selection_end: Option<u32>,
    snap_index: usize,
}

impl EditInfoSource {
    fn key(self) -> EditInfoKey {
        EditInfoKey {
            cursor_beat: self.cursor_beat.to_bits(),
            current_second: self.current_second.to_bits(),
            selection_anchor: self.selection_anchor.map(f32::to_bits),
            selection_end: self.selection_end.map(f32::to_bits),
            snap_index: self.snap_index,
        }
    }
}

struct PracticeEditLabels {
    title: Arc<str>,
    help_titles: [Arc<str>; 3],
    help_bodies: [Arc<str>; 3],
    info_suffix: Arc<str>,
}

/// Localized actor-ready Practice sidebar text owned by the game thread.
///
/// Static labels rebuild only on locale revision. The larger chart/status
/// payload rebuilds on locale, cursor, selection, or snap changes into one
/// retained scratch buffer, then publishes one shared status string. Capacity
/// is one fixed label set, one scratch buffer, and one shared string; there is
/// no eviction, pruning, synchronization, or background work. Stable actor
/// frames perform one revision load, one compact key comparison, and
/// shared-reference clones.
struct PracticeEditText {
    labels: Option<PracticeEditLabels>,
    info: Option<(EditInfoKey, Arc<str>)>,
    info_scratch: String,
    i18n_revision: u64,
}

impl PracticeEditText {
    const fn new() -> Self {
        Self {
            labels: None,
            info: None,
            info_scratch: String::new(),
            i18n_revision: u64::MAX,
        }
    }

    fn sync(&mut self, gameplay: &ActiveGameplayStage, source: EditInfoSource) {
        let revision = i18n::revision();
        let labels_dirty = self.labels.is_none() || self.i18n_revision != revision;
        if labels_dirty {
            self.labels = Some(PracticeEditLabels {
                title: i18n::tr("Practice", "TitlePracticeMode"),
                help_titles: [
                    i18n::tr("Practice", "HelpSidebarNavigatingTitle"),
                    i18n::tr("Practice", "HelpSidebarMenusTitle"),
                    i18n::tr("Practice", "HelpSidebarMiscTitle"),
                ],
                help_bodies: [
                    i18n::tr("Practice", "HelpSidebarNavigatingBody"),
                    i18n::tr("Practice", "HelpSidebarMenusBody"),
                    i18n::tr("Practice", "HelpSidebarMiscBody"),
                ],
                info_suffix: Arc::from(build_edit_info_suffix(gameplay)),
            });
            self.info = None;
            self.i18n_revision = revision;
        }

        let key = source.key();
        let info_dirty = self.info.as_ref().is_none_or(|(cached, _)| *cached != key);
        if info_dirty {
            let suffix = &self
                .labels
                .as_ref()
                .expect("Practice edit labels sync before info")
                .info_suffix;
            self.info_scratch.clear();
            build_edit_info_text_into(&mut self.info_scratch, source, suffix);
            self.info = Some((key, Arc::from(self.info_scratch.as_str())));
        }
    }
}

/// Localized rows retained for the active Practice menu on the app thread.
///
/// Capacity is one exact-size boxed slice for the screen lifetime. It warms on
/// the first visible menu frame and replaces only when the menu definition or
/// locale revision changes. There is no growth, eviction, pruning, locking, or
/// worker work on a stable frame; the revision and menu kind are the
/// invalidation instrumentation. Replaced rows drop during menu rendering and
/// remaining rows drop at screen teardown. A miss performs at most the 14
/// bounded Help-menu lookups and one boxed-slice allocation.
struct PracticeMenuText {
    kind: Option<PracticeMenuKind>,
    labels: Option<Box<[Arc<str>]>>,
    i18n_revision: u64,
}

impl PracticeMenuText {
    const fn new() -> Self {
        Self {
            kind: None,
            labels: None,
            i18n_revision: u64::MAX,
        }
    }

    fn sync(&mut self, kind: PracticeMenuKind) {
        let revision = i18n::revision();
        let current = self.labels.is_some()
            && self.i18n_revision == revision
            && self.kind == Some(kind);
        if current {
            return;
        }

        self.labels = Some(match kind {
            PracticeMenuKind::Main => PracticeMainMenuItem::ALL
                .into_iter()
                .map(|item| main_menu_label(item).get())
                .collect(),
            PracticeMenuKind::Help => HELP_MENU_LABELS.iter().map(|key| key.get()).collect(),
        });
        self.kind = Some(kind);
        self.i18n_revision = revision;
    }
}

pub type State = PracticeHost<gameplay_screen::State, PracticePresentation>;

use deadsync_assets::gameplay_presentation::PracticeGameplayHud;

impl PracticeGameplayHud for gameplay_screen::GameplayPresentation {
    fn set_practice_timing_labels(&mut self, labels: [Box<[PracticeTimingLabel]>; 2]) {
        self.set_practice_timing_labels(labels);
    }

    fn music_rate_changed(&mut self, stage: &ActiveGameplayStage) {
        gameplay_screen::sync_music_rate_text(stage, self);
    }

    fn machine_font(&self) -> deadsync_config::theme::MachineFont { self.machine_font() }
}

pub struct PracticePresentation {
    hud: profile_data::GameplayHudSnapshot,
    density_graph: PracticeDensityGraph,
    edit_text: PracticeEditText,
    menu_text: PracticeMenuText,
    edit_scroll_speed_index: usize,
    /// Localized presentation feedback, retained until its visibility expires.
    flash: Option<(Arc<str>, f32)>,
    pending_sfx: Vec<&'static str>,
}

fn main_menu_label(item: PracticeMainMenuItem) -> LookupKey {
    let key = match item {
        PracticeMainMenuItem::PlayWholeSong => "MenuPlayWholeSong",
        PracticeMainMenuItem::PlayCurrentToEnd => "MenuPlayCurrentToEnd",
        PracticeMainMenuItem::PlaySelection => "MenuPlaySelection",
        PracticeMainMenuItem::SetSelectionStart => "MenuSetSelectionStart",
        PracticeMainMenuItem::SetSelectionEnd => "MenuSetSelectionEnd",
        PracticeMainMenuItem::PlayerOptions => "MenuPracticeModeOptions",
        PracticeMainMenuItem::Exit => "MenuExit",
    };
    lookup_key("Practice", key)
}

const HELP_MENU_LABELS: [LookupKey; PracticeMenuKind::Help.row_count()] = [
    lookup_key("Practice", "HelpHoldUpDown"),
    lookup_key("Practice", "HelpSemicolonApostrophe"),
    lookup_key("Practice", "HelpCtrlUpDown"),
    lookup_key("Practice", "HelpHomeEnd"),
    lookup_key("Practice", "HelpLeftRight"),
    lookup_key("Practice", "HelpBracketKeys"),
    lookup_key("Practice", "HelpSpace"),
    lookup_key("Practice", "HelpShiftNavigate"),
    lookup_key("Practice", "HelpP"),
    lookup_key("Practice", "HelpF7Ticks"),
    lookup_key("Practice", "HelpF8Autoplay"),
    lookup_key("Practice", "HelpF6Autosync"),
    lookup_key("Practice", "HelpOffsetKeys"),
    lookup_key("Practice", "HelpEscEnter"),
];

const SNAP_LABELS: [&str; 9] = [
    "4th", "8th", "12th", "16th", "24th", "32nd", "48th", "64th", "192nd",
];
pub fn init(mut gameplay: gameplay_screen::State, runtime: PracticeRuntimeView) -> State {
    let session = PracticeSession::new(
        &mut gameplay.gameplay,
        PracticeEditorConfig {
            only_dedicated_menu_buttons: runtime.only_dedicated_menu_buttons,
            three_key_navigation: runtime.three_key_navigation,
            tab_acceleration: runtime.tab_acceleration,
        },
    );
    init_with_session(gameplay, runtime.hud, session)
}

pub fn init_with_session(
    mut gameplay: gameplay_screen::State,
    hud: profile_data::GameplayHudSnapshot,
    mut session: PracticeSession,
) -> State {
    let presentation = PracticePresentation::new(&gameplay.stage, &mut gameplay.presentation, hud);
    session.snap_display_to_cursor(&mut gameplay.stage.gameplay);
    State {
        gameplay,
        session,
        presentation,
    }
}

impl PracticePresentation {
    pub fn new(
        stage: &ActiveGameplayStage,
        gameplay_hud: &mut gameplay_screen::GameplayPresentation,
        hud: profile_data::GameplayHudSnapshot,
    ) -> Self {
        Self::for_gameplay(stage, gameplay_hud, hud)
    }

    pub fn new_mounted(
        stage: &ActiveGameplayStage,
        gameplay_hud: &mut impl PracticeGameplayHud,
        hud: profile_data::GameplayHudSnapshot,
    ) -> Self {
        Self::for_gameplay(stage, gameplay_hud, hud)
    }

    fn for_gameplay(
        stage: &ActiveGameplayStage,
        gameplay_hud: &mut impl PracticeGameplayHud,
        hud: profile_data::GameplayHudSnapshot,
    ) -> Self {
        let active_players = stage.num_players();
        let density_graph = build_practice_density_graph(stage);
        let timing_labels = std::array::from_fn(|player| {
            if player < active_players {
                stage.gameplay_chart(player).map_or_else(
                    || Vec::new().into_boxed_slice(),
                    |chart| compile_timing_labels(&chart.timing_segments),
                )
            } else {
                Vec::new().into_boxed_slice()
            }
        });
        gameplay_hud.set_practice_timing_labels(timing_labels);
        Self {
            hud,
            density_graph,
            edit_text: PracticeEditText::new(),
            menu_text: PracticeMenuText::new(),
            edit_scroll_speed_index: 0,
            flash: None,
            pending_sfx: Vec::with_capacity(8),
        }
    }

    pub const fn edit_scroll_speed_index(&self) -> usize {
        self.edit_scroll_speed_index
    }

    pub fn restore_edit_scroll_speed(&mut self, index: usize) {
        self.edit_scroll_speed_index = index.min(EDIT_SCROLL_SPEEDS.len() - 1);
    }

    pub fn editor_feedback(&mut self) -> EditorPresentation<'_> {
        EditorPresentation {
            flash: &mut self.flash,
            pending_sfx: &mut self.pending_sfx,
            music_rate_text_dirty: false,
        }
    }
}

impl<P: PracticeGameplayHud> PracticeLivePresentation<P> for PracticePresentation {
    type Feedback<'a> = EditorPresentation<'a>;
    type Effect = ThemeEffect;
    type EditSnapshot = usize;

    fn editor_feedback(&mut self) -> Self::Feedback<'_> {
        self.editor_feedback()
    }

    fn edit_snapshot(&self) -> Self::EditSnapshot {
        self.edit_scroll_speed_index()
    }

    fn restore_edit_snapshot(&mut self, snapshot: Self::EditSnapshot) {
        self.restore_edit_scroll_speed(snapshot);
    }

    fn advance_visuals(&mut self, delta_time: f32) {
        advance_flash(self, delta_time);
    }

    fn apply_playback_update(&mut self, update: PracticePlaybackUpdate) {
        apply_playback_update(self, update);
    }

    fn apply_view_request(&mut self, request: PracticeViewRequest) {
        apply_view_request(self, request);
    }

    fn append_effects(&mut self, effects: &mut Vec<Self::Effect>) {
        append_presentation_effects(self, ThemeEffect::None, effects);
    }
}

fn append_pending_effects(
    pending_rates: impl ExactSizeIterator<Item = f32>,
    pending_sfx: &mut Vec<&'static str>,
    effect: ThemeEffect,
    effects: &mut Vec<ThemeEffect>,
) {
    effects.reserve(
        pending_rates.len() + pending_sfx.len() + usize::from(!matches!(effect, ThemeEffect::None)),
    );
    effects.extend(pending_rates.map(|rate| {
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::SetMusicRate(rate),
        ))
    }));
    effects.extend(pending_sfx.drain(..).map(crate::effects::sfx));
    if !matches!(&effect, ThemeEffect::None) {
        debug_assert!(!matches!(&effect, ThemeEffect::Batch(_)));
        effects.push(effect);
    }
}

pub fn append_presentation_effects(
    presentation: &mut PracticePresentation,
    effect: ThemeEffect,
    effects: &mut Vec<ThemeEffect>,
) {
    append_pending_effects(std::iter::empty(), &mut presentation.pending_sfx, effect, effects);
}

/// Borrows only presentation storage while a game-owned editor operation runs.
pub struct EditorPresentation<'a> {
    flash: &'a mut Option<(Arc<str>, f32)>,
    pending_sfx: &'a mut Vec<&'static str>,
    music_rate_text_dirty: bool,
}

impl<P: PracticeGameplayHud> PracticeEditorPresentation<P> for EditorPresentation<'_> {
    fn emit(&mut self, game: &gameplay_screen::GameplayCoreState, feedback: PracticeEditorFeedback) {
        self.emit(game, feedback);
    }

    fn finish(self, stage: &ActiveGameplayStage, gameplay_hud: &mut P) {
        self.finish_for(stage, gameplay_hud);
    }
}

impl EditorPresentation<'_> {
    pub fn finish(
        self,
        stage: &ActiveGameplayStage,
        gameplay_hud: &mut gameplay_screen::GameplayPresentation,
    ) {
        self.finish_for(stage, gameplay_hud);
    }

    fn finish_for(self, stage: &ActiveGameplayStage, gameplay_hud: &mut impl PracticeGameplayHud) {
        if self.music_rate_text_dirty {
            gameplay_hud.music_rate_changed(stage);
        }
    }

    pub fn emit(
        &mut self,
        game: &gameplay_screen::GameplayCoreState,
        feedback: PracticeEditorFeedback,
    ) {
        match feedback {
            PracticeEditorFeedback::Sound(sound) => self.pending_sfx.push(match sound {
                PracticeEditorSound::Line => EDIT_LINE_SOUND,
                PracticeEditorSound::Marker => EDIT_MARKER_SOUND,
                PracticeEditorSound::Snap => EDIT_SNAP_SOUND,
                PracticeEditorSound::Invalid => EDIT_INVALID_SOUND,
                PracticeEditorSound::MenuOpenClose => "assets/sounds/start.ogg",
                PracticeEditorSound::MenuMove => "assets/sounds/change.ogg",
            }),
            PracticeEditorFeedback::PersistMusicRate(_) => unreachable!("session rate command"),
            PracticeEditorFeedback::SyncMusicRateText => self.music_rate_text_dirty = true,
            PracticeEditorFeedback::Flash(flash) => {
                let text = match flash {
                    PracticeEditorFlash::AreaMarkerStartSet => {
                        i18n::tr("Practice", "FlashAreaMarkerStartSet")
                    }
                    PracticeEditorFlash::AreaMarkerEndSet => {
                        i18n::tr("Practice", "FlashAreaMarkerEndSet")
                    }
                    PracticeEditorFlash::SelectionCleared => {
                        i18n::tr("Practice", "FlashSelectionCleared")
                    }
                    PracticeEditorFlash::InvalidSelectionStart => {
                        i18n::tr("Practice", "FlashInvalidSelectionStart")
                    }
                    PracticeEditorFlash::SelectionStartSet => {
                        i18n::tr("Practice", "FlashSelectionStartSet")
                    }
                    PracticeEditorFlash::InvalidSelectionEnd => {
                        i18n::tr("Practice", "FlashInvalidSelectionEnd")
                    }
                    PracticeEditorFlash::SelectionEndSet => {
                        i18n::tr("Practice", "FlashSelectionEndSet")
                    }
                    PracticeEditorFlash::MusicRate { rate } => {
                        music_rate_flash_text(game, "FlashMusicRate", rate)
                    }
                    PracticeEditorFlash::MusicRateLimit { rate } => {
                        music_rate_flash_text(game, "FlashMusicRateLimit", rate)
                    }
                    PracticeEditorFlash::Autoplay { enabled } => i18n::tr(
                        "Practice",
                        if enabled {
                            "FlashAutoplayOn"
                        } else {
                            "FlashAutoplayOff"
                        },
                    ),
                    PracticeEditorFlash::TimingTick(mode) => i18n::tr(
                        "Practice",
                        match mode {
                            GameplayTimingTickMode::Off => "FlashTicksOff",
                            GameplayTimingTickMode::Assist => "FlashTicksAssist",
                            GameplayTimingTickMode::Hit => "FlashTicksHit",
                            GameplayTimingTickMode::Beat => "FlashTicksBeat",
                        },
                    ),
                    PracticeEditorFlash::Autosync(mode) => i18n::tr(
                        "Practice",
                        match mode {
                            AutosyncMode::Off => "FlashAutosyncOff",
                            AutosyncMode::Song => "FlashAutosyncSong",
                            AutosyncMode::Machine => "FlashAutosyncMachine",
                        },
                    ),
                    PracticeEditorFlash::Offset { global, seconds } => {
                        let key = if global {
                            "FlashGlobalOffset"
                        } else {
                            "FlashSongOffset"
                        };
                        let ms = format!("{:+.0}", seconds * 1000.0);
                        normalize_flash_text(i18n::tr_fmt("Practice", key, &[("ms", &ms)]))
                    }
                };
                *self.flash = Some((text, FLASH_DURATION_SECS));
            }
        }
    }
}

fn with_session<R>(
    state: &mut State,
    operation: impl FnOnce(
        &mut PracticeSession,
        &mut gameplay_screen::GameplayCoreState,
        &mut EditorPresentation<'_>,
    ) -> R,
) -> R {
    let mut feedback = state.presentation.editor_feedback();
    let result = operation(&mut state.session, &mut state.gameplay.stage.gameplay, &mut feedback);
    feedback.finish(&state.gameplay.stage, &mut state.gameplay.presentation);
    result
}

pub fn apply_view_request(presentation: &mut PracticePresentation, request: PracticeViewRequest) {
    match request {
        PracticeViewRequest::ChangeEditScrollSpeed(delta) => change_edit_scroll_speed(presentation, delta),
        PracticeViewRequest::PlaybackStarted => presentation.flash = None,
        _ => {}
    }
}

fn apply_legacy_view_request(state: &mut State, request: PracticeViewRequest) -> ThemeEffect {
    apply_view_request(&mut state.presentation, request);
    match request {
        PracticeViewRequest::Navigate(PracticeDestination::PlayerOptions) => ThemeEffect::Navigate(Screen::PlayerOptions),
        PracticeViewRequest::Navigate(PracticeDestination::SelectMusic) => ThemeEffect::Navigate(Screen::SelectMusic),
        _ => ThemeEffect::None,
    }
}

pub fn on_enter(state: &mut State) {
    state.session.on_enter(&mut state.gameplay);
}

pub fn update(
    state: &mut State,
    delta_time: f32,
    audio_snapshot: GameplayAudioSnapshot,
    fallback_host_nanos: impl FnOnce() -> u64,
    snap_music_start: MusicStartSnap,
    effects: &mut Vec<ThemeEffect>,
) {
    advance(
        state,
        delta_time,
        audio_snapshot,
        fallback_host_nanos,
        snap_music_start,
    );
    append_pending_effects(
        state.session.drain_music_rates(),
        &mut state.presentation.pending_sfx,
        ThemeEffect::None,
        effects,
    );
}

pub fn advance(
    state: &mut State,
    delta_time: f32,
    audio_snapshot: GameplayAudioSnapshot,
    fallback_host_nanos: impl FnOnce() -> u64,
    snap_music_start: MusicStartSnap,
) {
    advance_flash(&mut state.presentation, delta_time);
    let playback = with_session(state, |session, game, presentation| {
        session.update(
            game,
            delta_time,
            audio_snapshot,
            fallback_host_nanos,
            snap_music_start,
            |game, feedback| presentation.emit(game, feedback),
        )
    });
    apply_playback_update(&mut state.presentation, playback);
}

#[inline]
pub fn advance_flash(presentation: &mut PracticePresentation, delta_time: f32) {
    if let Some((_, remaining)) = presentation.flash.as_mut() {
        *remaining -= delta_time;
        if *remaining <= 0.0 {
            presentation.flash = None;
        }
    }
}

#[inline]
pub fn apply_playback_update(presentation: &mut PracticePresentation, update: PracticePlaybackUpdate) {
    if update == PracticePlaybackUpdate::Restarted {
        presentation.flash = None;
    }
}

pub fn handle_input(
    state: &mut State,
    ev: &InputEvent,
    snap_music_start: MusicStartSnap,
    effects: &mut Vec<ThemeEffect>,
) {
    let effect = process_input(state, ev, snap_music_start);
    append_pending_effects(
        state.session.drain_music_rates(),
        &mut state.presentation.pending_sfx,
        effect,
        effects,
    );
}

pub fn process_input(
    state: &mut State,
    ev: &InputEvent,
    snap_music_start: MusicStartSnap,
) -> ThemeEffect {
    let request = with_session(state, |session, game, presentation| {
        session.handle_input(game, ev, snap_music_start, |game, feedback| {
            presentation.emit(game, feedback);
        })
    });
    apply_legacy_view_request(state, request)
}

pub fn handle_raw_key_event(
    state: &mut State,
    raw_key: &RawKeyboardEvent,
    snap_music_start: MusicStartSnap,
    effects: &mut Vec<ThemeEffect>,
) -> bool {
    let start_len = effects.len();
    let (consumed, effect) = process_key(
        state,
        &PracticeKeyEvent::from_raw(raw_key),
        snap_music_start,
    );
    append_pending_effects(
        state.session.drain_music_rates(),
        &mut state.presentation.pending_sfx,
        effect,
        effects,
    );
    consumed || effects.len() != start_len
}

pub fn process_key(
    state: &mut State,
    event: &PracticeKeyEvent,
    snap_music_start: MusicStartSnap,
) -> (bool, ThemeEffect) {
    let (consumed, request) = with_session(state, |session, game, presentation| {
        session.handle_raw_key(
            game,
            event,
            snap_music_start,
            |game, feedback| {
                presentation.emit(game, feedback);
            },
        )
    });
    let effect = apply_legacy_view_request(state, request);
    (consumed, effect)
}


mod render;
#[cfg(test)]
mod tests;

pub use render::{practice_view, push_overlay};
use render::{
    build_edit_info_suffix, build_edit_info_text_into, build_practice_density_graph,
    change_edit_scroll_speed, compile_timing_labels, music_rate_flash_text, normalize_flash_text,
};
#[cfg(test)]
use render::{
    PracticeNumber, fmt_itg_float, fmt_music_rate, practice_density_geom,
    practice_edit_beat_travel, practice_style_notefield_width, push_selection_info,
    rotate_practice_density_mesh, timing_speed_label,
};
