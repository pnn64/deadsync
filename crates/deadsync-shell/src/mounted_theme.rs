//! Presentation interfaces supplied by the executable at startup.

pub use crate::mounted_content_browser::{
    BrowserInstalledPack, BrowserPackShift, BrowserPreviewSkinModels, BrowserRipRequest,
    BrowserServices, BrowserSkinMount, BrowserSongRequest, ContentBrowserMount,
    InstalledContentBrowser,
};
pub use crate::mounted_evaluation::{EvaluationMount, InstalledEvaluation};
pub use crate::mounted_options::{InstalledOptions, OptionsInitRuntime, OptionsMount};
pub use crate::mounted_pad_config::{
    InstalledPadConfig, PadCommand, PadConfigMount, PadFilter,
};
pub use crate::mounted_player_options::{
    PlayerOptionsEditorMount, mount_player_options_editor,
};
pub use crate::mounted_post_song::{
    InstalledEvaluationSummary, InstalledGameOver, InstalledInitials, PostSongHostRuntime,
    PostSongMount,
};
pub use crate::mounted_profile_picker::{InstalledProfilePicker, ProfilePickerFactory};
pub use crate::mounted_select_course::{
    InstalledSelectCourse, MusicWheelRuntime, MusicWheelRuntimeRequestRuntime,
    MusicWheelScoreRuntime, MusicWheelSideRuntime, MusicWheelSlotRuntime,
    SelectCourseContextRuntime, SelectCourseMount, SelectCoursePresentationInitRuntime,
    SelectCourseRuntime,
};
pub use crate::mounted_select_music::{
    InstalledSelectMusic, SelectMusicInitHostRuntime, SelectMusicMount,
    SelectMusicRequestlineRuntime, SelectMusicRuntimeHost, SelectMusicSessionRuntime,
    SelectMusicSettingsHost, SelectMusicWheelToken,
};
pub use crate::mounted_selection_flow::{
    InstalledProfileLoad, InstalledSelectColor, InstalledSelectPlayMode, InstalledSelectStyle,
    SelectFlowHostRuntime, SelectionFlowMount,
};
pub use crate::mounted_service_screens::{
    InstalledArrowCloudLogin, InstalledCredits, InstalledGrooveStatsLogin,
    InstalledManageLocalProfiles, InstalledMappings, InstalledOverscanAdjustment,
    InstalledSandbox, InstalledSmxAssign, InstalledTestInput, InstalledTestLights,
    MappingsHostRuntime, MenuActionFn, ServiceScreensMount,
};
pub use crate::title_menu::InstalledMenu;
use deadlib_present::actors::Actor;
use deadlib_present::actors::TextContent;
use deadlib_render_core::BackendType;
use deadsync_assets::gameplay_presentation::{
    GameplayPresentationInit, GameplayRenderView, GameplayScreen, PracticeGameplayHud,
    PracticeTimingLabels,
    standard::{StandardGameplay, StandardGameplaySettings},
};
use deadsync_assets::gameplay_stage::{
    ActiveGameplayStage, GameplayCoreState, GameplayHost, GameplayStageAssets,
    GameplayStagePresenter, PracticeEditorPresentation, PracticeLivePresentation,
    PracticeStagePresenter, PreparedGameplayStage,
};
use deadsync_gameplay::practice::editor::PracticeEditorFeedback;
use deadsync_gameplay::practice::{PracticePlaybackUpdate, PracticeSession, PracticeViewRequest};
use deadsync_theme::app_requests::AppEffect;
use std::any::Any;
use std::fmt;
use deadsync_assets::language::LanguageBundle;
use deadsync_assets::progress::LibraryLoadView;
use deadsync_config::app_config::Config;
use deadsync_config::frame_pacing::VisibleStutterSample;
use deadsync_config::theme::{LogLevel, MachineFont, VersionOverlaySide};
use deadsync_core::input::MAX_PLAYERS;
use deadsync_online::gameplay_lobby::GameplayLobbySession;
use deadsync_profile_gameplay::stage_scores::GameplayScoreSnapshots;
use deadsync_score::CachedPlayerLeaderboardData;
use deadsync_song_lua::gameplay_presentation::{FramePresentationContext, SongFrameContent};
use deadsync_song_lua::playback::{FrameScratch, GameplayActorSegments};
use deadsync_theme::attract::AttractPresentation;
use deadsync_theme::color::{DifficultyColorScheme, JudgmentPalettePreset};
use deadsync_theme::views::{
    FrameStatsSample, FrameStatsSummary, GameplayHud, GameplayLivePresentation, HardTechArenaView,
    HeartRateView, OverlayAnchor, OverlayStyle, SmxSensorPadView,
};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use deadsync_theme::player_options::PlayerOptionsLayout;
use deadsync_theme::selection::{MusicWheelPresentation, SelectionPresentation};
use deadsync_theme::stage::{StageCardPresentation, StagePresentation};
use deadsync_theme::startup::StartupPresentation;
use deadsync_theme::system_options::SystemOptionsPresentation;
use deadsync_theme::views::GameplayStageView;
use deadsync_theme::{Screen, ThemeSounds, TransitionKind, TransitionMusic, TransitionState};

pub type BaseAssetManifest =
    deadlib_assets::AssetManifest<Vec<deadlib_assets::TextureAssetSpec>>;

pub type BaseAssetManifestFn = fn() -> BaseAssetManifest;

pub fn collect_asset_manifest<T: deadsync_theme::ThemeResources>() -> BaseAssetManifest {
    let manifest = T::asset_manifest();
    deadlib_assets::AssetManifest {
        fonts: manifest.fonts,
        textures: manifest.textures.collect(),
        embedded_pngs: manifest.embedded_pngs,
        texture_needs_repeat_sampler: manifest.texture_needs_repeat_sampler,
    }
}

pub type HardTechArenaOverlayFn = fn(&mut Vec<Actor>, Screen, bool, [Option<HardTechArenaView<'_>>; 2]);

#[derive(Clone, Copy)]
pub struct ThemeResourcesMount {
    pub base_manifest: BaseAssetManifestFn,
    pub base_sounds: ThemeSounds,
    pub fonts: &'static [deadlib_assets::FontAssetSpec],
    pub embedded_pngs: &'static [deadlib_assets::EmbeddedPng],
    pub sounds: ThemeSounds,
}

#[derive(Clone, Copy)]
pub struct ThemePaletteMount {
    pub judgment_preset: JudgmentPalettePreset,
    pub judgment_rgba: [[f32; 4]; 6],
    pub accent_rgba: fn(i32) -> [f32; 4],
    pub underglow_rgba: fn(i32, bool) -> [[f32; 4]; 2],
    pub difficulty_rgba: fn(&str, i32, DifficultyColorScheme) -> [f32; 4],
}

#[derive(Clone, Copy)]
pub struct ThemeLocaleMount {
    pub set_locale: fn(LanguageBundle),
    pub loading_label: fn() -> Arc<str>,
}

#[derive(Clone, Copy)]
pub struct ThemeOverlaysMount {
    pub hard_tech_arena: HardTechArenaOverlayFn,
    pub stats: fn(&mut Vec<Actor>, BackendType, f32, u32, Option<crate::diagnostics::TimingHealth>),
    pub stutter: fn(&mut Vec<Actor>, &[VisibleStutterSample]),
    pub version: fn(&mut Vec<Actor>, VersionOverlaySide, LogLevel, &'static str, Option<&'static str>),
    pub system_message: fn(&mut Vec<Actor>, Arc<str>),
    pub frame_stats: fn(
        &mut Vec<Actor>,
        &[FrameStatsSample],
        FrameStatsSummary,
        OverlayAnchor,
        bool,
        OverlayStyle,
        [f32; 2],
    ),
    pub tick_background: fn(f32),
    pub set_background_video_key: fn(Option<Arc<str>>),
    pub background_video: fn(&Config, bool) -> Option<&'static str>,
}

pub type PlayerOptionsLayoutFactory =
    Box<dyn Fn() -> Box<dyn PlayerOptionsLayout<Actor, TextContent>>>;
pub type StartupScreen = dyn StartupPresentation<Actor, LibraryLoadView, Config>;

pub type PracticePresentationFactory = fn(
    &ActiveGameplayStage,
    &mut MountedGameplay,
    deadsync_profile::GameplayHudSnapshot,
) -> MountedPractice;

pub struct ThemeMount {
    pub session_screen_support: deadsync_core::session_flow::SessionNavigationPolicy,
    pub title: Box<dyn FnOnce(i32, &Config) -> InstalledMenu>,
    pub startup: fn(i32) -> Box<StartupScreen>,
    pub transitions: ScreenTransitionMount,
    pub resources: ThemeResourcesMount,
    pub palette: ThemePaletteMount,
    pub locale: ThemeLocaleMount,
    pub overlays: ThemeOverlaysMount,
    pub profile_picker: ProfilePickerFactory,
    pub selection_flow: SelectionFlowMount,
    pub select_course: SelectCourseMount,
    pub select_music: SelectMusicMount,
    pub player_options_editor: PlayerOptionsEditorMount,
    pub evaluation: EvaluationMount,
    pub post_song: PostSongMount,
    pub service_screens: ServiceScreensMount,
    pub options: OptionsMount,
    pub pad_config: PadConfigMount,
    pub content_browser: ContentBrowserMount,
    pub practice: PracticePresentationFactory,
    pub stage: Box<dyn StagePresentation<Actor>>,
    pub stage_card: Option<Box<dyn StageCardPresentation<Actor>>>,
    pub session_end: Option<Box<dyn deadsync_theme::post_game::SessionEndPresentation<Actor>>>,
    pub gameplay: GameplayPresentationMount,
    pub practice_gameplay: GameplayPresentationMount,
    pub selection: Option<Box<dyn SelectionPresentation<Actor>>>,
    pub music_wheel: Option<Box<dyn MusicWheelPresentation<Actor>>>,
    pub player_options: Option<PlayerOptionsLayoutFactory>,
    pub system_options: Option<Box<dyn SystemOptionsPresentation<Actor>>>,
    pub attract: Option<Box<dyn AttractPresentation<Actor>>>,
    pub chat: fn() -> Box<ChatPresentation>,
    pub request_toast: fn() -> Box<RequestToastPresentation>,
}

/// Fallback presentation for screens without their own mounted transitions.
#[derive(Clone, Copy)]
pub struct ScreenTransitionMount {
    pub kind: fn(Screen, Screen) -> TransitionKind,
    pub actor_entry_seconds: fn(Screen) -> Option<f32>,
    pub actor_exit_seconds: fn(Screen) -> f32,
    pub skip_entry_fade: fn(Screen, Screen) -> bool,
    pub entry: fn(Screen) -> (Vec<Actor>, f32),
    pub exit: fn(Screen, Screen) -> (Vec<Actor>, f32),
    pub screen_alpha: fn(Screen, &TransitionState<Screen>) -> f32,
    pub music: fn(Screen, Screen, TransitionKind, &Config) -> TransitionMusic,
    pub stop_screen_sfx_on_exit: fn(Screen, Screen) -> bool,
    pub entry_sound: fn(Screen) -> Option<&'static str>,
    pub exit_sound: fn(Screen, Screen) -> Option<&'static str>,
}

pub type ChatPresentation = dyn deadsync_theme::views::TwitchChatPresentation<
        Actor,
        deadsync_online::twitch::Entry,
        deadsync_config::streaming::TwitchOptions,
    >;

pub type RequestToastPresentation = dyn deadsync_theme::views::RequestToastPresentation<
        Actor,
        deadsync_config::requestline::RequestlineOptions,
    >;

/// Stage construction calls `prepare` and `build` on the loader thread, before live Lua is attached.
#[derive(Clone, Copy)]
pub struct GameplayPresentationMount {
    pub prepare: fn(&mut PreparedGameplayStage),
    pub build: fn(
        &ActiveGameplayStage,
        GameplayStageAssets,
        &GameplayStageView,
        &Config,
        Option<GameplayPresentationInit>,
        GameplayScoreSnapshots,
    ) -> MountedGameplay,
    pub smx_overlay_alpha: fn(bool, &TransitionState<Screen>) -> f32,
}

pub trait GameplayPresenter:
    GameplayScreen<GameplayLobbySession, GameplayHud<Actor>>
    + GameplayLivePresentation<GameplayCoreState>
{
}

impl<T> GameplayPresenter for T where
    T: GameplayScreen<GameplayLobbySession, GameplayHud<Actor>>
        + GameplayLivePresentation<GameplayCoreState>
{
}

/// One mounted presenter per stage. Dispatch happens at the screen boundary.
pub struct MountedGameplay(GameplayMount);

/// Read the joined lobby code when the standard gameplay HUD draws it.
pub fn gameplay_lobby_code(lobby: &GameplayLobbySession) -> Option<&str> {
    lobby
        .runtime_view()
        .snapshot
        .joined_lobby
        .as_ref()
        .map(|lobby| lobby.code.as_str())
}

/// Resolve the machine settings used by the standard gameplay presenter.
pub fn standard_gameplay_settings(config: &Config) -> StandardGameplaySettings {
    StandardGameplaySettings {
        translated_titles: config.translated_titles,
        center_single_notefield: config.center_1player_notefield,
        background_brightness: config.bg_brightness,
        background_color: config.gameplay_bg_color,
        machine_font: config.machine_font,
    }
}

enum GameplayMount {
    Custom(Box<dyn GameplayPresenter>),
    Standard(Box<StandardGameplay<GameplayLobbySession>>),
}

impl MountedGameplay {
    pub fn new(presentation: impl GameplayPresenter + 'static) -> Self {
        Self(GameplayMount::Custom(Box::new(presentation)))
    }

    pub fn standard(presentation: StandardGameplay<GameplayLobbySession>) -> Self {
        Self(GameplayMount::Standard(Box::new(presentation)))
    }
}

impl Deref for MountedGameplay {
    type Target = dyn GameplayScreen<GameplayLobbySession, GameplayHud<Actor>>;

    fn deref(&self) -> &Self::Target {
        match &self.0 {
            GameplayMount::Custom(presenter) => presenter.as_ref(),
            GameplayMount::Standard(presenter) => presenter.as_ref(),
        }
    }
}

impl DerefMut for MountedGameplay {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match &mut self.0 {
            GameplayMount::Custom(presenter) => presenter.as_mut(),
            GameplayMount::Standard(presenter) => presenter.as_mut(),
        }
    }
}

impl GameplayStagePresenter<GameplayLobbySession> for MountedGameplay {
    type View = GameplayRenderView;
    type Policy = ();

    fn compose_stage_frame(
        &mut self,
        stage: &ActiveGameplayStage,
        lobby: &GameplayLobbySession,
        song: &mut FrameScratch,
        actors: &mut Vec<Actor>,
        context: FramePresentationContext<'_, Self::View, Self::Policy>,
        content: SongFrameContent,
    ) -> GameplayActorSegments {
        self.deref_mut()
            .compose_stage_frame(stage, lobby, song, actors, context, content)
    }

    fn append_song_lua_exit(&self, actors: &mut Vec<Actor>, fade_progress: f32) {
        self.deref().append_song_lua_exit(actors, fade_progress);
    }
}

impl GameplayLivePresentation<GameplayCoreState> for MountedGameplay {
    fn update_gameplay_visuals(&mut self, game: &GameplayCoreState, delta_time: f32) {
        match &mut self.0 {
            GameplayMount::Custom(presenter) => presenter.update_gameplay_visuals(game, delta_time),
            GameplayMount::Standard(presenter) => presenter.update_visuals(game, delta_time),
        }
    }

    fn sync_leaderboards(&mut self, updates: [Option<CachedPlayerLeaderboardData>; MAX_PLAYERS]) {
        if let GameplayMount::Custom(presenter) = &mut self.0 {
            presenter.sync_leaderboards(updates);
        }
    }

    fn sync_itl_cmod_warning(&mut self, warnings: [bool; MAX_PLAYERS]) {
        match &mut self.0 {
            GameplayMount::Custom(presenter) => presenter.sync_itl_cmod_warning(warnings),
            GameplayMount::Standard(presenter) => presenter.set_cmod_warning(warnings),
        }
    }

    fn toggle_lobby_hud(&mut self) {
        match &mut self.0 {
            GameplayMount::Custom(presenter) => presenter.toggle_lobby_hud(),
            GameplayMount::Standard(presenter) => presenter.toggle_lobby(),
        }
    }

    fn sync_smx_sensors(&mut self, views: [Option<SmxSensorPadView>; MAX_PLAYERS]) {
        if let GameplayMount::Custom(presenter) = &mut self.0 {
            presenter.sync_smx_sensors(views);
        }
    }

    fn sync_heart_rate(&mut self, generation: (u64, u64), view: HeartRateView) {
        if let GameplayMount::Custom(presenter) = &mut self.0 {
            presenter.sync_heart_rate(generation, view);
        }
    }
}

impl PracticeGameplayHud for MountedGameplay {
    fn machine_font(&self) -> MachineFont {
        self.deref().machine_font()
    }

    fn set_practice_timing_labels(&mut self, labels: PracticeTimingLabels) {
        self.deref_mut().set_practice_timing_labels(labels);
    }

    fn music_rate_changed(&mut self, stage: &ActiveGameplayStage) {
        self.deref_mut().music_rate_changed(stage);
    }
}

trait PracticeSnapshotValue: fmt::Debug {
    fn into_any(self: Box<Self>) -> Box<dyn Any>;
}

impl<T: fmt::Debug + 'static> PracticeSnapshotValue for T {
    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

pub struct PracticePresentationSnapshot(Box<dyn PracticeSnapshotValue>);

impl fmt::Debug for PracticePresentationSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

trait MountedPracticeFeedbackInner {
    fn emit(&mut self, game: &GameplayCoreState, feedback: PracticeEditorFeedback);
    fn finish(self: Box<Self>, stage: &ActiveGameplayStage, gameplay_hud: &mut MountedGameplay);
}

struct TypedPracticeFeedback<F>(F);

impl<F: PracticeEditorPresentation<MountedGameplay>> MountedPracticeFeedbackInner
    for TypedPracticeFeedback<F>
{
    fn emit(&mut self, game: &GameplayCoreState, feedback: PracticeEditorFeedback) {
        self.0.emit(game, feedback);
    }

    fn finish(self: Box<Self>, stage: &ActiveGameplayStage, gameplay_hud: &mut MountedGameplay) {
        self.0.finish(stage, gameplay_hud);
    }
}

pub struct MountedPracticeFeedback<'a>(Box<dyn MountedPracticeFeedbackInner + 'a>);

impl PracticeEditorPresentation<MountedGameplay> for MountedPracticeFeedback<'_> {
    fn emit(&mut self, game: &GameplayCoreState, feedback: PracticeEditorFeedback) {
        self.0.emit(game, feedback);
    }

    fn finish(self, stage: &ActiveGameplayStage, gameplay_hud: &mut MountedGameplay) {
        self.0.finish(stage, gameplay_hud);
    }
}

trait MountedPracticeInner {
    fn frame_view(&self, session: &PracticeSession) -> GameplayRenderView;
    fn append_practice_overlay(
        &mut self,
        actors: &mut Vec<Actor>,
        gameplay: &GameplayHost<GameplayLobbySession, MountedGameplay>,
        session: &PracticeSession,
    );
    fn editor_feedback(&mut self) -> MountedPracticeFeedback<'_>;
    fn edit_snapshot(&self) -> PracticePresentationSnapshot;
    fn restore_edit_snapshot(&mut self, snapshot: PracticePresentationSnapshot);
    fn advance_visuals(&mut self, delta_time: f32);
    fn apply_playback_update(&mut self, update: PracticePlaybackUpdate);
    fn apply_view_request(&mut self, request: PracticeViewRequest);
    fn append_effects(&mut self, effects: &mut Vec<AppEffect>);
}

impl<Q> MountedPracticeInner for Q
where
    Q: PracticeStagePresenter<GameplayLobbySession, MountedGameplay>
        + PracticeLivePresentation<MountedGameplay, Effect = AppEffect>,
    Q::EditSnapshot: fmt::Debug + 'static,
{
    fn frame_view(&self, session: &PracticeSession) -> GameplayRenderView {
        PracticeStagePresenter::frame_view(self, session)
    }

    fn append_practice_overlay(
        &mut self,
        actors: &mut Vec<Actor>,
        gameplay: &GameplayHost<GameplayLobbySession, MountedGameplay>,
        session: &PracticeSession,
    ) {
        PracticeStagePresenter::append_practice_overlay(self, actors, gameplay, session);
    }

    fn editor_feedback(&mut self) -> MountedPracticeFeedback<'_> {
        MountedPracticeFeedback(Box::new(TypedPracticeFeedback(
            PracticeLivePresentation::editor_feedback(self),
        )))
    }

    fn edit_snapshot(&self) -> PracticePresentationSnapshot {
        PracticePresentationSnapshot(Box::new(PracticeLivePresentation::edit_snapshot(self)))
    }

    fn restore_edit_snapshot(&mut self, snapshot: PracticePresentationSnapshot) {
        let value = *snapshot
            .0
            .into_any()
            .downcast::<Q::EditSnapshot>()
            .expect("practice edit snapshot type mismatch");
        PracticeLivePresentation::restore_edit_snapshot(self, value);
    }

    fn advance_visuals(&mut self, delta_time: f32) {
        PracticeLivePresentation::advance_visuals(self, delta_time);
    }

    fn apply_playback_update(&mut self, update: PracticePlaybackUpdate) {
        PracticeLivePresentation::apply_playback_update(self, update);
    }

    fn apply_view_request(&mut self, request: PracticeViewRequest) {
        PracticeLivePresentation::apply_view_request(self, request);
    }

    fn append_effects(&mut self, effects: &mut Vec<AppEffect>) {
        PracticeLivePresentation::append_effects(self, effects);
    }
}

pub struct MountedPractice(Box<dyn MountedPracticeInner>);

impl MountedPractice {
    pub fn new<Q>(presentation: Q) -> Self
    where
        Q: PracticeStagePresenter<GameplayLobbySession, MountedGameplay>
            + PracticeLivePresentation<MountedGameplay, Effect = AppEffect>
            + 'static,
        Q::EditSnapshot: fmt::Debug + 'static,
    {
        Self(Box::new(presentation))
    }
}

impl PracticeStagePresenter<GameplayLobbySession, MountedGameplay> for MountedPractice {
    fn frame_view(&self, session: &PracticeSession) -> GameplayRenderView {
        self.0.frame_view(session)
    }

    fn append_practice_overlay(
        &mut self,
        actors: &mut Vec<Actor>,
        gameplay: &GameplayHost<GameplayLobbySession, MountedGameplay>,
        session: &PracticeSession,
    ) {
        self.0.append_practice_overlay(actors, gameplay, session);
    }
}

impl PracticeLivePresentation<MountedGameplay> for MountedPractice {
    type Feedback<'a> = MountedPracticeFeedback<'a>;
    type Effect = AppEffect;
    type EditSnapshot = PracticePresentationSnapshot;

    fn editor_feedback(&mut self) -> Self::Feedback<'_> {
        self.0.editor_feedback()
    }

    fn edit_snapshot(&self) -> Self::EditSnapshot {
        self.0.edit_snapshot()
    }

    fn restore_edit_snapshot(&mut self, snapshot: Self::EditSnapshot) {
        self.0.restore_edit_snapshot(snapshot);
    }

    fn advance_visuals(&mut self, delta_time: f32) {
        self.0.advance_visuals(delta_time);
    }

    fn apply_playback_update(&mut self, update: PracticePlaybackUpdate) {
        self.0.apply_playback_update(update);
    }

    fn apply_view_request(&mut self, request: PracticeViewRequest) {
        self.0.apply_view_request(request);
    }

    fn append_effects(&mut self, effects: &mut Vec<Self::Effect>) {
        self.0.append_effects(effects);
    }
}
