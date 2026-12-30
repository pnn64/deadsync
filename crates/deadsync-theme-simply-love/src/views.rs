use deadlib_render_core::{ClockDomainTrace, PresentModeTrace};
use deadsync_assets::noteskin::Noteskin;
use deadsync_input::Keymap;
use deadsync_profile::{PlayMode, PlayStyle, PlayerSide};
use std::path::PathBuf;
use std::sync::Arc;

use deadsync_theme::views::{
    AudioTimingView, CourseGraphStageView, CourseStageView, DensityGraphView, EvaluationView,
    FrameStatsSample, ScoreboxSideView, SelectedCourseView, TimingHealthView,
};

/// Concrete evaluation view used by the Simply Love screens.
pub type ScoreInfo = EvaluationView<Arc<Noteskin>, PlayerSide>;
pub type CourseGraphStage = CourseGraphStageView;
pub type CourseStagePlan = CourseStageView;
pub type SelectedCoursePlan = SelectedCourseView;
pub type DensityGraphSource = DensityGraphView;
pub type TimingHealth = TimingHealthView<PresentModeTrace, ClockDomainTrace, AudioTimingView>;

pub use deadsync_theme::post_game::PostSelectStageView;

/// Shell-prepared visual policy shared by screen backgrounds and screen bars.
#[derive(Clone, Copy, Debug)]
pub struct SimplyLoveVisualPolicyView {
    pub background: VisualBackgroundView,
    pub assets: &'static crate::visual_styles::Assets,
    pub machine_font: deadsync_config::theme::MachineFont,
    pub title_logo_texture_key: Option<&'static str>,
    pub srpg10_tint: bool,
    pub screen_bar: ScreenBarBackgroundView,
    pub holiday_cheer: bool,
}

impl PartialEq for SimplyLoveVisualPolicyView {
    /// Same fields and order as a derived comparison. Style assets come from a
    /// static table, so frame caches usually match by pointer before comparing
    /// every asset path.
    fn eq(&self, other: &Self) -> bool {
        self.background == other.background
            && (std::ptr::eq(self.assets, other.assets) || self.assets == other.assets)
            && self.machine_font == other.machine_font
            && self.title_logo_texture_key == other.title_logo_texture_key
            && self.srpg10_tint == other.srpg10_tint
            && self.screen_bar == other.screen_bar
            && self.holiday_cheer == other.holiday_cheer
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VisualBackgroundView {
    #[default]
    Tiled,
    Technique,
    Srpg,
    Ecs15,
}

impl SimplyLoveVisualPolicyView {
    pub fn from_config(config: &deadsync_config::app_config::Config) -> Self {
        use crate::{color, visual_styles};

        let srpg10 = config.visual_style.is_srpg()
            && matches!(config.srpg_variant, deadsync_config::theme::SrpgVariant::Srpg10);
        let ecs15 = visual_styles::ecs15_active(config.visual_style, config.srpg_variant);
        let background = match config.visual_style {
            _ if ecs15 => VisualBackgroundView::Ecs15,
            deadsync_config::theme::VisualStyle::Technique => VisualBackgroundView::Technique,
            deadsync_config::theme::VisualStyle::Srpg9 => VisualBackgroundView::Srpg,
            _ => VisualBackgroundView::Tiled,
        };
        let screen_bar = match config
            .machine_bar_color
            .resolve(config.visual_style.presentation_style(config.srpg_variant))
        {
            deadsync_config::theme::MachineBarColor::Default => ScreenBarBackgroundView::Default,
            deadsync_config::theme::MachineBarColor::Colored => ScreenBarBackgroundView::Colored(if srpg10 {
                color::srpg10_rgba(config.theme_color)
            } else if ecs15 {
                color::decorative_rgba(config.theme_color)
            } else {
                color::srpg9_rgba(config.theme_color)
            }),
            deadsync_config::theme::MachineBarColor::Transparent => ScreenBarBackgroundView::Transparent,
        };

        Self {
            background,
            assets: visual_styles::for_style_and_variant(config.visual_style, config.srpg_variant),
            machine_font: config.machine_font,
            title_logo_texture_key: if ecs15 {
                Some(visual_styles::ECS15_TITLE_LOGO)
            } else {
                srpg10.then_some(visual_styles::SRPG10_TITLE_LOGO)
            },
            srpg10_tint: srpg10,
            screen_bar,
            holiday_cheer: crate::holiday::active(config),
        }
    }

    /// The selected style's shared background movie, if video is enabled.
    #[must_use]
    pub fn background_video(self, enabled: bool) -> Option<&'static str> {
        self.assets
            .shared_background_video
            .filter(|_| enabled && !self.holiday_cheer)
    }

    /// ECS15 replaces menu backdrops but retains Technique on music selection.
    #[must_use]
    pub fn music_selection_background(self) -> Self {
        if self.background == VisualBackgroundView::Ecs15 {
            Self {
                background: VisualBackgroundView::Technique,
                assets: crate::visual_styles::for_style(
                    deadsync_config::theme::VisualStyle::Technique,
                ),
                ..self
            }
        } else {
            self
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ScreenBarBackgroundView {
    #[default]
    Default,
    Colored([f32; 4]),
    Transparent,
}

impl Default for SimplyLoveVisualPolicyView {
    fn default() -> Self {
        Self {
            background: VisualBackgroundView::Tiled,
            assets: crate::visual_styles::for_style(deadsync_config::theme::VisualStyle::Hearts),
            machine_font: deadsync_config::theme::MachineFont::default(),
            title_logo_texture_key: None,
            srpg10_tint: false,
            screen_bar: ScreenBarBackgroundView::Default,
            holiday_cheer: false,
        }
    }
}

/// Simply Love presentation preferences used while constructing Gameplay state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameplayPolicyView {
    pub translated_titles: bool,
    pub center_single_notefield: bool,
    pub background_brightness: f32,
    pub background_color: deadlib_present::color::Color,
    pub smx_input: bool,
    pub zmod_rating_box_text: bool,
    pub difficulty_color_scheme: deadsync_theme::color::DifficultyColorScheme,
    pub show_bpm_decimal: bool,
    pub bpm_position: deadsync_config::theme::GameplayBpmPosition,
    pub machine_font: deadsync_config::theme::MachineFont,
    pub scorebox_pane_filter: deadsync_score::SelectMusicScoreboxFilter,
}

impl Default for GameplayPolicyView {
    fn default() -> Self {
        Self::from_config(&deadsync_config::app_config::Config::default(), Default::default())
    }
}

impl GameplayPolicyView {
    pub fn from_config(
        config: &deadsync_config::app_config::Config,
        scorebox_pane_filter: deadsync_score::SelectMusicScoreboxFilter,
    ) -> Self {
        Self {
            translated_titles: config.translated_titles,
            center_single_notefield: config.center_1player_notefield,
            background_brightness: config.bg_brightness,
            background_color: config.gameplay_bg_color,
            smx_input: config.smx_input,
            zmod_rating_box_text: config.zmod_rating_box_text,
            difficulty_color_scheme: config.difficulty_color_scheme,
            show_bpm_decimal: config.show_bpm_decimal,
            bpm_position: config.gameplay_bpm_position,
            machine_font: config.machine_font,
            scorebox_pane_filter,
        }
    }
}

pub use deadsync_profile_gameplay::stage_scores::GameplayScoreSnapshots as GameplayScoreInitView;

/// Shell-prepared presentation policy and local HUD identity.
#[derive(Clone, Debug)]
pub struct GameplayRuntimeView {
    pub policy: GameplayPolicyView,
    pub play_style: PlayStyle,
    pub player_side: PlayerSide,
    pub joined: [bool; 2],
}

impl Default for GameplayRuntimeView {
    fn default() -> Self {
        Self {
            policy: GameplayPolicyView::default(),
            play_style: PlayStyle::default(),
            player_side: PlayerSide::default(),
            joined: [true, false],
        }
    }
}

/// Shell-prepared song-lifetime HUD identity plus the initial live Gameplay
/// context.
#[derive(Clone, Debug)]
pub struct GameplayInitView {
    pub runtime: GameplayRuntimeView,
    pub hud: deadsync_profile::GameplayHudSnapshot,
    pub judgment_palettes: [deadsync_theme::color::JudgmentPalette; 2],
    pub scores: GameplayScoreInitView,
}

impl Default for GameplayInitView {
    fn default() -> Self {
        Self {
            runtime: GameplayRuntimeView::default(),
            hud: deadsync_profile::GameplayHudSnapshot {
                play_style: PlayStyle::default(),
                player_side: PlayerSide::default(),
                p1: deadsync_profile::GameplayHudPlayerSnapshot {
                    joined: true,
                    guest: true,
                    ..Default::default()
                },
                p2: deadsync_profile::GameplayHudPlayerSnapshot::default(),
            },
            judgment_palettes: [crate::color::SIMPLY_LOVE_JUDGMENT_PALETTE; 2],
            scores: GameplayScoreInitView::default(),
        }
    }
}

/// Shell-prepared runtime policy and HUD routing consumed by Practice.
#[derive(Clone, Debug)]
pub struct PracticeRuntimeView {
    pub only_dedicated_menu_buttons: bool,
    pub three_key_navigation: bool,
    pub tab_acceleration: bool,
    pub hud: deadsync_profile::GameplayHudSnapshot,
}

impl Default for PracticeRuntimeView {
    fn default() -> Self {
        Self {
            only_dedicated_menu_buttons: false,
            three_key_navigation: false,
            tab_acceleration: true,
            hud: GameplayInitView::default().hud,
        }
    }
}

pub use deadsync_profile_gameplay::stage_options::{
    JudgmentPaletteChoiceView, PlayerOptionsPlayerView, PlayerOptionsPolicyView,
};

/// Standalone Simply Love initializer with the theme's legacy defaults.
#[derive(Clone, Debug)]
pub struct PlayerOptionsInitView {
    pub policy: PlayerOptionsPolicyView,
    pub play_style: PlayStyle,
    pub player_side: PlayerSide,
    pub joined: [bool; 2],
    pub music_rate: f32,
    pub players: [PlayerOptionsPlayerView; 2],
    pub judgment_palettes: Vec<JudgmentPaletteChoiceView>,
}

impl Default for PlayerOptionsInitView {
    fn default() -> Self {
        Self {
            policy: PlayerOptionsPolicyView::default(),
            play_style: PlayStyle::default(),
            player_side: PlayerSide::default(),
            joined: [true, false],
            music_rate: 1.0,
            players: std::array::from_fn(|_| PlayerOptionsPlayerView::default()),
            judgment_palettes: vec![JudgmentPaletteChoiceView {
                id: crate::color::JUDGMENT_PRESET.id.to_owned(),
                name: crate::color::JUDGMENT_PRESET.name.to_owned(),
                palette: crate::color::SIMPLY_LOVE_JUDGMENT_PALETTE,
            }],
        }
    }
}

impl From<PlayerOptionsInitView> for deadsync_profile_gameplay::stage_options::PlayerOptionsView {
    fn from(view: PlayerOptionsInitView) -> Self {
        Self {
            policy: view.policy,
            play_style: view.play_style,
            player_side: view.player_side,
            joined: view.joined,
            music_rate: view.music_rate,
            players: view.players,
            judgment_palettes: view.judgment_palettes,
        }
    }
}

pub use deadsync_theme::service_screens::{MappingsHostView, OverscanAdjustmentView};

/// Shell-prepared keymap state consumed by Simply Love's mappings screen.
#[derive(Clone, Debug)]
pub struct MappingsRuntimeView {
    pub keymap: Keymap,
    pub game: deadsync_config::theme::GameFlag,
    pub machine_font: deadsync_config::theme::MachineFont,
    pub input_debounce_seconds: f32,
    pub dedicated_three_key_nav: bool,
}

impl MappingsRuntimeView {
    #[must_use]
    pub fn from_host(
        host: MappingsHostView<Keymap, deadsync_config::theme::GameFlag>,
        config: &deadsync_config::app_config::Config,
    ) -> Self {
        Self {
            keymap: host.keymap,
            game: host.game,
            machine_font: config.machine_font,
            input_debounce_seconds: host.input_debounce_seconds,
            dedicated_three_key_nav: host.dedicated_three_key_nav,
        }
    }
}

impl Default for MappingsRuntimeView {
    fn default() -> Self {
        Self {
            keymap: deadsync_input::default_keymap(),
            game: deadsync_config::theme::GameFlag::default(),
            machine_font: deadsync_config::theme::MachineFont::default(),
            input_debounce_seconds: 0.02,
            dedicated_three_key_nav: false,
        }
    }
}

pub use deadsync_theme::selection::{SelectFlowHostView, SelectFlowPlayerView};

/// Shell-prepared config and session state for Select Color, Style, and Mode.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectFlowRuntimeView {
    pub primary_side: usize,
    pub players: [SelectFlowPlayerView; 2],
    pub game: deadsync_config::theme::GameFlag,
    pub play_style: PlayStyle,
    pub play_mode: PlayMode,
    pub premium_free_available: bool,
    pub color_index: i32,
}

impl SelectFlowRuntimeView {
    #[must_use]
    pub fn from_host(
        host: SelectFlowHostView<deadsync_config::theme::GameFlag, PlayStyle, PlayMode>,
    ) -> Self {
        Self {
            primary_side: host.primary_side,
            players: host.players,
            game: host.game,
            play_style: host.play_style,
            play_mode: host.play_mode,
            premium_free_available: host.premium_free_available,
            color_index: host.color_index,
        }
    }
}

pub use deadsync_theme::post_game::{PostSongHostView, PostSongPlayerView};

#[derive(Clone, Debug)]
pub struct PostSongRuntimeView {
    pub players: [PostSongPlayerView; 2],
    pub play_style: PlayStyle,
    pub player_side: PlayerSide,
    pub machine_font: deadsync_config::theme::MachineFont,
    pub translated_titles: bool,
    pub zmod_rating_box_text: bool,
    pub difficulty_color_scheme: deadsync_theme::color::DifficultyColorScheme,
    pub three_key_navigation: bool,
    pub srpg10_visuals: bool,
    pub machine_leaderboards:
        std::collections::HashMap<String, Vec<deadsync_score::LeaderboardEntry>>,
}

impl PostSongRuntimeView {
    #[must_use]
    pub fn from_host(
        host: PostSongHostView<PlayStyle, PlayerSide>,
        config: &deadsync_config::app_config::Config,
    ) -> Self {
        Self {
            players: host.players,
            play_style: host.play_style,
            player_side: host.player_side,
            machine_font: config.machine_font,
            translated_titles: config.translated_titles,
            zmod_rating_box_text: config.zmod_rating_box_text,
            difficulty_color_scheme: config.difficulty_color_scheme,
            three_key_navigation: config.three_key_navigation,
            srpg10_visuals: config.visual_style.is_srpg()
                && matches!(
                    config.srpg_variant,
                    deadsync_config::theme::SrpgVariant::Srpg10
                ),
            machine_leaderboards: host.machine_leaderboards,
        }
    }
}

impl Default for PostSongRuntimeView {
    fn default() -> Self {
        Self {
            players: std::array::from_fn(|_| {
                PostSongPlayerView::with_palette(crate::color::SIMPLY_LOVE_JUDGMENT_PALETTE)
            }),
            play_style: PlayStyle::default(),
            player_side: PlayerSide::default(),
            machine_font: deadsync_config::theme::MachineFont::default(),
            translated_titles: false,
            zmod_rating_box_text: false,
            difficulty_color_scheme: deadsync_theme::color::DifficultyColorScheme::default(),
            three_key_navigation: false,
            srpg10_visuals: false,
            machine_leaderboards: std::collections::HashMap::default(),
        }
    }
}

/// Shell-owned Evaluation policy copied into theme state at screen entry and
/// refreshed while the screen is active.
#[derive(Clone, Copy, Debug)]
pub struct EvaluationPolicyView {
    pub enable_groovestats: bool,
    pub enable_arrowcloud: bool,
    pub autosubmit_course_scores_individually: bool,
    pub submit_arrowcloud_fails: bool,
    pub smooth_histogram: bool,
    pub shade_scatterplot_judgments: bool,
    pub only_dedicated_menu_buttons: bool,
    pub three_key_navigation: bool,
    pub machine_easter_eggs: bool,
    pub machine_nice_sound: bool,
    pub show_gameplay_timer: bool,
    pub translated_titles: bool,
    pub transparent_panels: bool,
    pub srpg10_visuals: bool,
    pub machine_font: deadsync_config::theme::MachineFont,
    pub zmod_rating_box_text: bool,
    pub difficulty_color_scheme: deadsync_theme::color::DifficultyColorScheme,
    pub breakdown_style: deadsync_config::theme::BreakdownStyle,
}

impl EvaluationPolicyView {
    #[must_use]
    pub const fn from_config(config: &deadsync_config::app_config::Config) -> Self {
        Self {
            enable_groovestats: config.enable_groovestats,
            enable_arrowcloud: config.enable_arrowcloud,
            autosubmit_course_scores_individually: config.autosubmit_course_scores_individually,
            submit_arrowcloud_fails: config.submit_arrowcloud_fails,
            smooth_histogram: config.smooth_histogram,
            shade_scatterplot_judgments: config.shade_scatterplot_judgments,
            only_dedicated_menu_buttons: config.only_dedicated_menu_buttons,
            three_key_navigation: config.three_key_navigation,
            machine_easter_eggs: config.machine_easter_eggs,
            machine_nice_sound: config.machine_nice_sound,
            show_gameplay_timer: config.show_select_music_gameplay_timer,
            translated_titles: config.translated_titles,
            transparent_panels: matches!(
                config
                    .machine_evaluation_style
                    .resolve(config.visual_style.presentation_style(config.srpg_variant)),
                deadsync_config::theme::MachineEvaluationStyle::Transparent
            ),
            srpg10_visuals: config.visual_style.is_srpg()
                && matches!(
                    config.srpg_variant,
                    deadsync_config::theme::SrpgVariant::Srpg10
                ),
            machine_font: config.machine_font,
            zmod_rating_box_text: config.zmod_rating_box_text,
            difficulty_color_scheme: config.difficulty_color_scheme,
            breakdown_style: config.select_music_breakdown_style,
        }
    }
}

impl Default for EvaluationPolicyView {
    fn default() -> Self {
        Self::from_config(&deadsync_config::app_config::Config::default())
    }
}

pub use deadsync_theme::evaluation::{
    EvaluationHostContext, EvaluationHostRuntime, EvaluationPlayerView, EvaluationSubmissionView,
    GrooveStatsService as SimplyLoveGrooveStatsService,
};

/// Session and machine context needed by Evaluation's pure screen logic.
#[derive(Clone, Debug)]
pub struct EvaluationContextView {
    pub policy: EvaluationPolicyView,
    pub play_style: deadsync_profile::PlayStyle,
    pub player_side: deadsync_profile::PlayerSide,
    pub players: [EvaluationPlayerView; 2],
}

impl EvaluationContextView {
    #[must_use]
    pub fn from_host(
        host: EvaluationHostContext<deadsync_profile::PlayStyle, deadsync_profile::PlayerSide>,
        config: &deadsync_config::app_config::Config,
    ) -> Self {
        Self {
            policy: EvaluationPolicyView::from_config(config),
            play_style: host.play_style,
            player_side: host.player_side,
            players: host.players,
        }
    }
}

impl Default for EvaluationContextView {
    fn default() -> Self {
        let mut players = std::array::from_fn(|_| {
            EvaluationPlayerView::with_palette(crate::color::SIMPLY_LOVE_JUDGMENT_PALETTE)
        });
        players[0].joined = true;
        players[0].guest = true;
        Self {
            policy: EvaluationPolicyView::default(),
            play_style: deadsync_profile::PlayStyle::default(),
            player_side: deadsync_profile::PlayerSide::default(),
            players,
        }
    }
}

pub use deadsync_theme::select_music::{
    MUSIC_WHEEL_SLOT_COUNT, MusicWheelRankSource, MusicWheelSideRuntimeRequest,
    MusicWheelSlotRuntimeRequest, SelectCoursePolicyView, SelectCourseScoreRequest,
    SelectCourseScoreView, SelectMusicDownloadView, SelectMusicHistorySideView,
    SelectMusicHistoryView, SelectMusicInitHostView, SelectMusicLastPlayedView,
    SelectMusicLeaderboardRequest, SelectMusicLeaderboardSideView, SelectMusicLeaderboardView,
    SelectMusicPadProfileView, SelectMusicPlaylistView, SelectMusicProfileView,
    SelectMusicRuntimeHostView, SelectMusicScoreboxRequest,
};

pub type MusicWheelRuntimeRequest<'a> = deadsync_theme::select_music::MusicWheelRuntimeRequest<
    'a,
    deadsync_config::theme::SelectMusicWheelScoreMode,
    deadsync_config::theme::SelectMusicWheelScoreType,
>;
pub type MusicWheelScoreView = deadsync_theme::select_music::MusicWheelScoreView<
    deadsync_config::theme::SelectMusicWheelScoreType,
>;
pub type MusicWheelSideRuntimeView = deadsync_theme::select_music::MusicWheelSideRuntimeView<
    deadsync_config::theme::SelectMusicWheelScoreType,
>;
pub type MusicWheelSlotRuntimeView = deadsync_theme::select_music::MusicWheelSlotRuntimeView<
    deadsync_config::theme::SelectMusicWheelScoreType,
>;
pub type MusicWheelRuntimeView = deadsync_theme::select_music::MusicWheelRuntimeView<
    deadsync_profile::PlayStyle,
    deadsync_config::theme::SelectMusicWheelScoreType,
>;
pub type SelectCourseRuntimeView = deadsync_theme::select_music::SelectCourseRuntimeView<
    deadsync_profile::PlayStyle,
    deadsync_config::theme::SelectMusicWheelScoreType,
>;
pub type SelectCourseContextView = deadsync_theme::select_music::SelectCourseContextView<
    deadsync_profile::PlayStyle,
    deadsync_profile::PlayerSide,
>;
pub type SelectCoursePresentationInitView =
    deadsync_theme::select_music::SelectCoursePresentationInitView<
        deadsync_profile::PlayStyle,
        deadsync_profile::PlayerSide,
    >;
pub type SelectMusicSessionView = deadsync_theme::select_music::SelectMusicSessionView<
    deadsync_profile::PlayStyle,
    deadsync_profile::PlayerSide,
>;
pub type SelectMusicRequestlineView = deadsync_theme::select_music::SelectMusicRequestlineView<
    PlayerSide,
    deadsync_config::requestline::RequestlineVisual,
    deadsync_online::requestline::Status,
    deadsync_online::requestline::QueueSnapshot,
>;

pub(crate) trait SelectMusicSessionExt {
    fn side_joined(self, side: deadsync_profile::PlayerSide) -> bool;
    fn side_guest(self, side: deadsync_profile::PlayerSide) -> bool;
}

impl SelectMusicSessionExt for SelectMusicSessionView {
    #[inline(always)]
    fn side_joined(self, side: deadsync_profile::PlayerSide) -> bool {
        self.joined[deadsync_profile::player_side_index(side)]
    }

    #[inline(always)]
    fn side_guest(self, side: deadsync_profile::PlayerSide) -> bool {
        self.guest[deadsync_profile::player_side_index(side)]
    }
}

pub(crate) trait SelectMusicProfileExt {
    fn display_name(&self, side: deadsync_profile::PlayerSide) -> &str;
    fn local_profile_id(&self, side: deadsync_profile::PlayerSide) -> Option<&str>;
}

impl SelectMusicProfileExt for SelectMusicProfileView {
    #[inline(always)]
    fn display_name(&self, side: deadsync_profile::PlayerSide) -> &str {
        &self.display_names[deadsync_profile::player_side_index(side)]
    }

    #[inline(always)]
    fn local_profile_id(&self, side: deadsync_profile::PlayerSide) -> Option<&str> {
        self.local_profile_ids[deadsync_profile::player_side_index(side)].as_deref()
    }
}

/// Shell-prepared cache, policy, and profile state used while resolving
/// dynamic courses.
#[derive(Clone, Debug, Default)]
pub struct SelectCourseInitView {
    pub song_packs: Vec<deadsync_chart::SongPack>,
    pub courses: Vec<deadsync_simfile::runtime_cache::CourseData>,
    pub played_chart_counts: Vec<(String, u32)>,
    pub chart_grades: Vec<(String, u8)>,
    pub translated_titles: bool,
    pub last_course_path: Option<PathBuf>,
    pub last_course_difficulty: Option<String>,
    pub context: SelectCourseContextView,
}

pub use deadsync_theme::profile_picker::{LocalProfileView, ManageLocalProfilesView};
pub use deadsync_profile::picker::{ProfilePickerEntryView, ProfilePickerView};

/// Config-derived Select Music state replaced only when the compiled frame
/// policy changes or the screen is re-entered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectMusicSettingsView {
    pub arrow_bounce_offset: f32,
    pub policy: SelectMusicPolicyView,
    pub sync_graph_mode: deadsync_config::theme::SyncGraphMode,
    pub sync_graph_orientation: null_or_die::GraphOrientation,
    pub sync_graph_origin: deadsync_config::null_or_die::GraphOrigin,
    pub sync_confidence_percent: u8,
}

impl SelectMusicSettingsView {
    #[must_use]
    pub fn from_config(
        config: &deadsync_config::app_config::Config,
        reflex_connected: bool,
        show_random_entries: bool,
    ) -> Self {
        let mut policy = SelectMusicPolicyView::from_config(config, show_random_entries);
        policy.fsr_profiles |= reflex_connected;
        Self {
            arrow_bounce_offset: -10.0 * config.global_offset_seconds,
            policy,
            sync_graph_mode: config.null_or_die_sync_graph,
            sync_graph_orientation: config.null_or_die_graph_orientation,
            sync_graph_origin: config.null_or_die_graph_origin,
            sync_confidence_percent: config.null_or_die_confidence_percent,
        }
    }
}

/// Shell-prepared runtime data consumed by Simply Love's Select Music screen.
#[derive(Clone, Debug, Default)]
pub struct SelectMusicRuntimeView {
    /// Replacement session routing emitted only when its profile snapshot changes.
    pub session: Option<SelectMusicSessionView>,
    /// Replacement profile identity emitted only when its snapshot changes.
    pub profiles: Option<SelectMusicProfileView>,
    /// Refreshed only when the active local profile IDs change.
    pub favorites: Option<deadsync_profile::FavoriteSnapshot>,
    /// Refreshed on demand from the shell-owned pad-config cache.
    pub pad_profiles: Option<[Vec<SelectMusicPadProfileView>; 2]>,
    pub audio_playback: deadsync_theme::views::AudioPlaybackView,
    /// Replacement lobby view emitted on worker changes or reconnect deadlines.
    pub lobby: Option<SimplyLoveLobbyRuntimeView>,
    /// Replacement rows emitted only when the download runtime generation changes.
    pub downloads: Option<Vec<SelectMusicDownloadView>>,
    /// Replacement snapshot emitted only when the shop runtime changes.
    pub srpg_shop: Option<Arc<deadsync_online::srpg_shop::SrpgShopSnapshot>>,
    /// Replacement Requestline state emitted only when it changes.
    pub requestline: Option<SelectMusicRequestlineView>,
    /// Replacement config state emitted only when the compiled policy changes.
    pub settings: Option<SelectMusicSettingsView>,
    /// Replacement snapshot emitted only when wheel inputs or score data change.
    pub music_wheel: Option<MusicWheelRuntimeView>,
    /// Replacement panes emitted only when chart, profile, or score data changes.
    pub scoreboxes: Option<[ScoreboxSideView; 2]>,
    /// Replacement overlay data emitted only when its request or cache changes.
    pub leaderboard: Option<SelectMusicLeaderboardView>,
    /// Replacement availability emitted when `GrooveStats` status or policy changes.
    pub unlock_downloads_available: Option<bool>,
    /// Completed download event emitted only when the worker queue changes.
    pub ready_song_reload_dirs: Option<Vec<PathBuf>>,
}

impl SelectMusicRuntimeView {
    #[must_use]
    pub fn from_host(
        host: SelectMusicRuntimeHostView<
            deadsync_profile::PlayStyle,
            deadsync_profile::PlayerSide,
            deadsync_config::theme::SelectMusicWheelScoreType,
            deadsync_profile::FavoriteSnapshot,
            SimplyLoveLobbyRuntimeView,
            deadsync_online::srpg_shop::SrpgShopSnapshot,
            deadsync_config::requestline::RequestlineVisual,
            deadsync_online::requestline::Status,
            deadsync_online::requestline::QueueSnapshot,
            (deadsync_config::app_config::Config, bool, bool),
        >,
    ) -> Self {
        Self {
            session: host.session,
            profiles: host.profiles,
            favorites: host.favorites,
            pad_profiles: host.pad_profiles,
            audio_playback: host.audio_playback,
            lobby: host.lobby,
            downloads: host.downloads,
            srpg_shop: host.srpg_shop,
            requestline: host.requestline,
            settings: host.settings.map(|(config, reflex_connected, show_random_entries)| {
                SelectMusicSettingsView::from_config(&config, reflex_connected, show_random_entries)
            }),
            music_wheel: host.music_wheel,
            scoreboxes: host.scoreboxes,
            leaderboard: host.leaderboard,
            unlock_downloads_available: host.unlock_downloads_available,
            ready_song_reload_dirs: host.ready_song_reload_dirs,
        }
    }
}

pub use deadsync_assets::progress::{
    ApplyReplayGainEvent as SimplyLoveApplyReplayGainEvent,
    ContentReloadEvent as SimplyLoveContentReloadEvent,
    ContentReloadPhase as SimplyLoveContentReloadPhase,
};

/// Shell-prepared online lobby state consumed by Simply Love lobby-aware screens.
pub use deadsync_online::gameplay_lobby::LobbyRuntimeView as SimplyLoveLobbyRuntimeView;

/// Shell-prepared runtime data consumed by Simply Love's Evaluation screen.
#[derive(Clone, Debug, Default)]
pub struct EvaluationRuntimeView {
    /// Replacement values are present only when their source generation or
    /// explicit refresh deadline changes. The screen retains prior values.
    pub context: Option<EvaluationContextView>,
    pub lobby: Option<SimplyLoveLobbyRuntimeView>,
    pub groovestats_service: Option<SimplyLoveGrooveStatsService>,
    pub submissions: Option<[EvaluationSubmissionView; 2]>,
    pub scoreboxes: Option<[ScoreboxSideView; 2]>,
    pub favorites: Option<[bool; 2]>,
}

impl EvaluationRuntimeView {
    #[must_use]
    pub fn from_host(
        host: EvaluationHostRuntime<
            deadsync_profile::PlayStyle,
            deadsync_profile::PlayerSide,
            SimplyLoveLobbyRuntimeView,
        >,
        config: &deadsync_config::app_config::Config,
    ) -> Self {
        Self {
            context: host
                .context
                .map(|context| EvaluationContextView::from_host(context, config)),
            lobby: host.lobby,
            groovestats_service: host.groovestats_service,
            submissions: host.submissions,
            scoreboxes: host.scoreboxes,
            favorites: host.favorites,
        }
    }
}

/// Filesystem- and runtime-derived data prepared when Select Music is entered.
#[derive(Clone, Debug, Default)]
pub struct SelectMusicInitView {
    pub songs_root: PathBuf,
    pub song_scan_roots: Vec<PathBuf>,
    pub courses_root: PathBuf,
    pub song_packs: Vec<deadsync_chart::SongPack>,
    pub playlists: Vec<SelectMusicPlaylistView>,
    pub history: SelectMusicHistoryView,
    pub policy: SelectMusicPolicyView,
    pub session: SelectMusicSessionView,
    pub profiles: SelectMusicProfileView,
    pub profile_picker: ProfilePickerView,
    pub last_played: SelectMusicLastPlayedView,
    pub favorites: deadsync_profile::FavoriteSnapshot,
    pub known_packs: deadsync_profile::KnownPackSnapshot,
}

impl SelectMusicInitView {
    #[must_use]
    pub fn from_host(
        host: SelectMusicInitHostView<
            deadsync_profile::PlayStyle,
            deadsync_profile::PlayerSide,
            ProfilePickerView,
            deadsync_profile::FavoriteSnapshot,
            deadsync_profile::KnownPackSnapshot,
        >,
        config: &deadsync_config::app_config::Config,
    ) -> Self {
        Self {
            songs_root: host.songs_root,
            song_scan_roots: host.song_scan_roots,
            courses_root: host.courses_root,
            song_packs: host.song_packs,
            playlists: host.playlists,
            history: host.history,
            policy: SelectMusicPolicyView::from_config(config, host.show_random_entries),
            session: host.session,
            profiles: host.profiles,
            profile_picker: host.profile_picker,
            last_played: host.last_played,
            favorites: host.favorites,
            known_packs: host.known_packs,
        }
    }
}

pub use deadsync_theme::system_options::{
    BookkeepingView, OptionsPackSyncView, OptionsSongPackView,
};

pub type OptionsInitView = deadsync_theme::system_options::OptionsInitView<
    deadsync_config::app_config::Config,
    deadsync_config::judgment_palettes::JudgmentPaletteCatalog,
    deadsync_profile::PlayerOptionsData,
    crate::SimplyLoveScoreImportProfile,
>;

/// Shell-prepared media policy consumed by Simply Love's Select Music screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectMusicMediaPolicyView {
    pub show_banners: bool,
    pub show_cdtitles: bool,
    pub show_folder_stats: bool,
    pub show_previews: bool,
    pub preview_loop: bool,
    pub preview_starts_immediately: bool,
    pub show_preview_marker: bool,
    pub replay_gain: bool,
    pub song_select_bg_mode: deadsync_config::theme::SelectMusicSongSelectBgMode,
}

/// Shell-prepared score and tournament policy consumed by Simply Love's wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectMusicWheelPolicyView {
    pub show_grades: bool,
    pub show_lamps: bool,
    pub itl_rank_mode: deadsync_config::theme::SelectMusicItlRankMode,
    pub score_mode: deadsync_config::theme::SelectMusicWheelScoreMode,
    pub score_type: deadsync_config::theme::SelectMusicWheelScoreType,
    pub show_failed_scores: bool,
    pub show_itl_points: bool,
}

impl SelectMusicWheelPolicyView {
    #[inline(always)]
    #[must_use]
    pub const fn token_bits(self) -> u64 {
        let mut bits = 0u64;
        if self.show_grades {
            bits |= 1 << 0;
        }
        if self.show_lamps {
            bits |= 1 << 1;
        }
        if self.show_failed_scores {
            bits |= 1 << 2;
        }
        if self.show_itl_points {
            bits |= 1 << 3;
        }
        bits |= (self.itl_rank_mode as u64) << 8;
        bits |= (self.score_mode as u64) << 16;
        bits |= (self.score_type as u64) << 24;
        bits
    }
}

impl Default for SelectMusicWheelPolicyView {
    fn default() -> Self {
        Self {
            show_grades: false,
            show_lamps: false,
            itl_rank_mode: deadsync_config::theme::SelectMusicItlRankMode::None,
            score_mode: deadsync_config::theme::SelectMusicWheelScoreMode::Events,
            score_type: deadsync_config::theme::SelectMusicWheelScoreType::Itg,
            show_failed_scores: false,
            show_itl_points: false,
        }
    }
}

/// Shell-prepared wheel and menu interaction policy for Select Music.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectMusicInteractionPolicyView {
    pub wheel_switch_speed: u8,
    pub wheel_style: deadsync_config::theme::SelectMusicWheelStyle,
    pub show_random_entries: bool,
    pub hide_inactive_series: bool,
    pub initial_sort: deadsync_config::theme::SelectMusicSort,
    pub remember_last_sort: bool,
    pub series_source: deadsync_config::theme::SelectMusicSeriesSource,
    pub new_pack_mode: deadsync_config::theme::NewPackMode,
    pub show_srpg_shop: bool,
    pub srpg10_visuals: bool,
    pub practice_shortcut: deadlib_platform::input::KeyCode,
    pub song_search_shortcut: deadlib_platform::input::KeyCode,
    pub reload_shortcut: deadlib_platform::input::KeyCode,
    pub test_input_shortcut: deadlib_platform::input::KeyCode,
}

impl Default for SelectMusicInteractionPolicyView {
    fn default() -> Self {
        Self {
            wheel_switch_speed: deadsync_config::defaults::DEFAULT_MUSIC_WHEEL_SWITCH_SPEED,
            wheel_style: deadsync_config::theme::SelectMusicWheelStyle::Itg,
            show_random_entries: false,
            hide_inactive_series: false,
            initial_sort: deadsync_config::theme::SelectMusicSort::Series,
            remember_last_sort: false,
            series_source: deadsync_config::theme::SelectMusicSeriesSource::PackIni,
            new_pack_mode: deadsync_config::theme::NewPackMode::Disabled,
            show_srpg_shop: deadsync_config::defaults::DEFAULT_SHOW_SRPG_SHOP,
            srpg10_visuals: false,
            practice_shortcut: deadlib_platform::input::KeyCode::KeyP,
            song_search_shortcut: deadlib_platform::input::KeyCode::KeyS,
            reload_shortcut: deadlib_platform::input::KeyCode::KeyL,
            test_input_shortcut: deadlib_platform::input::KeyCode::KeyT,
        }
    }
}

/// Saved display preferences and available services for Select Music.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectMusicPresentationPolicyView {
    pub show_golf_pars: bool,
    pub show_scorebox: bool,
    pub scorebox_cycle_enabled: bool,
    pub scorebox_in_step_pane: bool,
    pub show_stage_display: bool,
    pub show_gameplay_timer: bool,
    pub step_artist_box_mode: deadsync_config::theme::SelectMusicStepArtistBoxMode,
    pub breakdown_style: deadsync_config::theme::BreakdownStyle,
    pub pattern_info_mode: deadsync_config::theme::SelectMusicPatternInfoMode,
    pub chart_info_peak_nps: bool,
    pub chart_info_effective_bpm: bool,
    pub chart_info_matrix_rating: bool,
    pub show_breakdown: bool,
    pub pack_ini_offsets: bool,
    pub default_sync_offset: deadsync_config::theme::DefaultSyncOffset,
    pub difficulty_color_scheme: deadsync_theme::color::DifficultyColorScheme,
}

impl Default for SelectMusicPresentationPolicyView {
    fn default() -> Self {
        Self {
            show_golf_pars: false,
            show_scorebox: deadsync_config::defaults::DEFAULT_SHOW_SELECT_MUSIC_SCOREBOX,
            scorebox_cycle_enabled: deadsync_score::select_music_scorebox_filter_has_any(
                deadsync_score::SelectMusicScoreboxFilter {
                    groovestats_itg: deadsync_config::defaults::DEFAULT_GROOVESTATS_SCOREBOX_ITG,
                    groovestats_ex: deadsync_config::defaults::DEFAULT_GROOVESTATS_SCOREBOX_EX,
                    groovestats_events:
                        deadsync_config::defaults::DEFAULT_GROOVESTATS_SCOREBOX_EVENTS,
                    arrowcloud_regular: deadsync_config::options::arrowcloud_regular_boards_shown(
                        None,
                        deadsync_config::defaults::DEFAULT_ENABLE_GROOVESTATS,
                    ),
                    arrowcloud_events: deadsync_config::defaults::DEFAULT_ARROWCLOUD_EVENT_BOARDS,
                    golf: false,
                    events_first: true,
                },
            ),
            scorebox_in_step_pane: false,
            show_stage_display: deadsync_config::defaults::DEFAULT_SHOW_SELECT_MUSIC_STAGE_DISPLAY,
            show_gameplay_timer:
                deadsync_config::defaults::DEFAULT_SHOW_SELECT_MUSIC_GAMEPLAY_TIMER,
            step_artist_box_mode: deadsync_config::theme::SelectMusicStepArtistBoxMode::Default,
            breakdown_style: deadsync_config::theme::BreakdownStyle::Sl,
            pattern_info_mode: deadsync_config::theme::SelectMusicPatternInfoMode::Tech,
            chart_info_peak_nps:
                deadsync_config::defaults::DEFAULT_SELECT_MUSIC_CHART_INFO_PEAK_NPS,
            chart_info_effective_bpm:
                deadsync_config::defaults::DEFAULT_SELECT_MUSIC_CHART_INFO_EFFECTIVE_BPM,
            chart_info_matrix_rating:
                deadsync_config::defaults::DEFAULT_SELECT_MUSIC_CHART_INFO_MATRIX_RATING,
            show_breakdown: deadsync_config::defaults::DEFAULT_SHOW_SELECT_MUSIC_BREAKDOWN,
            pack_ini_offsets: deadsync_config::defaults::DEFAULT_MACHINE_PACK_INI_OFFSETS,
            default_sync_offset: deadsync_config::theme::DefaultSyncOffset::Null,
            difficulty_color_scheme: deadsync_theme::color::DifficultyColorScheme::SimplyLove,
        }
    }
}

/// Runtime/config policy used to expose Select Music features and input paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectMusicPolicyView {
    pub machine_font: deadsync_config::theme::MachineFont,
    pub dedicated_menu_only: bool,
    pub three_key_navigation: bool,
    pub fsr_profiles: bool,
    pub replays: bool,
    pub profile_switch: bool,
    pub keyboard_features: bool,
    pub allow_song_deletion: bool,
    pub media: SelectMusicMediaPolicyView,
    pub wheel: SelectMusicWheelPolicyView,
    pub interaction: SelectMusicInteractionPolicyView,
    pub presentation: SelectMusicPresentationPolicyView,
}

impl SelectMusicPolicyView {
    #[must_use]
    pub fn from_config(
        config: &deadsync_config::app_config::Config,
        show_random_entries: bool,
    ) -> Self {
        Self {
            machine_font: config.machine_font,
            dedicated_menu_only: config.only_dedicated_menu_buttons,
            three_key_navigation: config.three_key_navigation,
            fsr_profiles: config.use_fsrs,
            replays: config.machine_enable_replays,
            profile_switch: config.allow_switch_profile_in_menu,
            keyboard_features: config.keyboard_features,
            allow_song_deletion: config.allow_song_deletion,
            media: SelectMusicMediaPolicyView {
                show_banners: config.show_select_music_banners,
                show_cdtitles: config.show_select_music_cdtitles,
                show_folder_stats: config.show_select_music_folder_stats,
                show_previews: config.show_select_music_previews,
                preview_loop: config.select_music_preview_loop,
                preview_starts_immediately: config.select_music_preview_starts_immediately,
                show_preview_marker: config.show_select_music_preview_marker,
                replay_gain: config.enable_replaygain,
                song_select_bg_mode: config.select_music_song_select_bg_mode,
            },
            wheel: SelectMusicWheelPolicyView {
                show_grades: config.show_music_wheel_grades,
                show_lamps: config.show_music_wheel_lamps,
                itl_rank_mode: config.select_music_itl_rank_mode,
                score_mode: config.select_music_wheel_score_mode,
                score_type: config.select_music_wheel_score_type,
                show_failed_scores: config.select_music_wheel_show_fails,
                show_itl_points: config.select_music_wheel_itl_points,
            },
            interaction: SelectMusicInteractionPolicyView {
                wheel_switch_speed: config.music_wheel_switch_speed,
                wheel_style: config.select_music_wheel_style,
                show_random_entries,
                hide_inactive_series: config.hide_inactive_series,
                initial_sort: config
                    .select_music_default_sort
                    .resolve(config.select_music_last_sort),
                remember_last_sort: matches!(
                    config.select_music_default_sort,
                    deadsync_config::theme::SelectMusicDefaultSort::LastUsed
                ),
                series_source: config.select_music_series_source,
                new_pack_mode: config.select_music_new_pack_mode,
                show_srpg_shop: config.show_srpg_shop,
                srpg10_visuals: config.visual_style.is_srpg()
                    && matches!(
                        config.srpg_variant,
                        deadsync_config::theme::SrpgVariant::Srpg10
                    ),
                practice_shortcut: config.music_select_shortcut_practice,
                song_search_shortcut: config.music_select_shortcut_song_search,
                reload_shortcut: config.music_select_shortcut_load_songs,
                test_input_shortcut: config.music_select_shortcut_test_input,
            },
            presentation: SelectMusicPresentationPolicyView {
                show_golf_pars: config.enable_golf && config.select_music_show_golf_pars,
                show_scorebox: config.show_select_music_scorebox,
                scorebox_cycle_enabled: deadsync_score::select_music_scorebox_filter_has_any(
                    deadsync_profile_gameplay::stage_scores::scorebox_pane_filter(config),
                ),
                scorebox_in_step_pane: config.select_music_scorebox_placement
                    == deadsync_config::theme::SelectMusicScoreboxPlacement::StepPane,
                show_stage_display: config.show_select_music_stage_display,
                show_gameplay_timer: config.show_select_music_gameplay_timer,
                step_artist_box_mode: config.select_music_step_artist_box_mode,
                breakdown_style: config.select_music_breakdown_style,
                pattern_info_mode: config.select_music_pattern_info_mode,
                chart_info_peak_nps: config.select_music_chart_info_peak_nps,
                chart_info_effective_bpm: config.select_music_chart_info_effective_bpm,
                chart_info_matrix_rating: config.select_music_chart_info_matrix_rating,
                show_breakdown: config.show_select_music_breakdown,
                pack_ini_offsets: config.machine_pack_ini_offsets,
                default_sync_offset: config.machine_default_sync_offset,
                difficulty_color_scheme: config.difficulty_color_scheme,
            },
        }
    }
}

pub use deadsync_theme::select_music::DensityGraphSlot as SimplyLoveDensityGraphSlot;
pub(crate) use deadsync_theme::select_music::DensityGraphSlot;

pub use deadsync_theme::main_menu::{
    MainMenuArrowCloudError, MainMenuArrowCloudStatus, MainMenuGrooveError, MainMenuGrooveStatus,
    MainMenuSmxConflictView,
};
pub type MainMenuRuntimeView = deadsync_theme::main_menu::MainMenuRuntimeView<
    deadsync_config::theme::GameFlag,
    deadsync_config::coin::CoinMode,
>;
pub use deadsync_theme::system_options::{
    FfmpegPhase as SimplyLoveFfmpegPhase, ReleaseAssetView as SimplyLoveReleaseAssetView,
    ReleaseView as SimplyLoveReleaseView, UpdateErrorKind as SimplyLoveUpdateErrorKind,
    UpdatePhase as SimplyLoveUpdatePhase, UpdaterCapabilities as SimplyLoveUpdaterCapabilities,
    UpdaterView as SimplyLoveUpdaterView, WorkshopPhase as SimplyLoveWorkshopPhase,
};

/// Number of bins in Simply Love's frame-interval histogram.
pub const HISTOGRAM_BINS: usize = 32;

/// Fill `out` with Simply Love's frame-interval histogram. The final bin
/// absorbs overflow.
pub fn frame_histogram(
    samples: &[FrameStatsSample],
    out: &mut [u32; HISTOGRAM_BINS],
    bin_width_us: u32,
) {
    *out = [0; HISTOGRAM_BINS];
    let bin_width_us = bin_width_us.max(1);
    for sample in samples {
        if sample.is_empty() {
            continue;
        }
        let idx = (sample.frame_us / bin_width_us).min(HISTOGRAM_BINS as u32 - 1) as usize;
        out[idx] = out[idx].saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gameplay_policy_carries_presentation_fields() {
        let config = deadsync_config::app_config::Config {
            machine_font: deadsync_config::theme::MachineFont::Mega,
            bg_brightness: 0.42,
            gameplay_bg_color: deadlib_present::color::Color::from_hex("#123456")
                .expect("test color should parse"),
            smx_input: true,
            zmod_rating_box_text: true,
            show_bpm_decimal: true,
            gameplay_bpm_position: deadsync_config::theme::GameplayBpmPosition::NearField,
            ..Default::default()
        };
        let policy = GameplayPolicyView::from_config(&config, Default::default());

        assert_eq!(policy.machine_font, config.machine_font);
        assert_eq!(policy.background_brightness, config.bg_brightness);
        assert_eq!(policy.background_color, config.gameplay_bg_color);
        assert_eq!(policy.smx_input, config.smx_input);
        assert_eq!(policy.zmod_rating_box_text, config.zmod_rating_box_text);
        assert_eq!(policy.show_bpm_decimal, config.show_bpm_decimal);
        assert_eq!(policy.bpm_position, config.gameplay_bpm_position);
    }

    #[test]
    fn histogram_ignores_empty_samples_and_absorbs_overflow() {
        let samples = [
            FrameStatsSample::empty(),
            FrameStatsSample {
                host_nanos: 1,
                frame_us: 1_500,
                ..FrameStatsSample::empty()
            },
            FrameStatsSample {
                host_nanos: 2,
                frame_us: 100_000,
                ..FrameStatsSample::empty()
            },
        ];
        let mut bins = [0; HISTOGRAM_BINS];
        frame_histogram(&samples, &mut bins, 1_000);
        assert_eq!(bins[1], 1);
        assert_eq!(bins[HISTOGRAM_BINS - 1], 1);
    }
}

#[cfg(test)]
mod visual_policy_tests {
    use super::*;
    use crate::{color, visual_styles};

    #[test]
    fn visual_policy_resolves_runtime_style_and_bar_choices() {
        let mut config = deadsync_config::app_config::Config {
            visual_style: deadsync_config::theme::VisualStyle::Technique,
            machine_bar_color: deadsync_config::theme::MachineBarColor::Transparent,
            ..Default::default()
        };
        let technique = SimplyLoveVisualPolicyView::from_config(&config);
        assert_eq!(technique.background, VisualBackgroundView::Technique);
        assert_eq!(technique.screen_bar, ScreenBarBackgroundView::Transparent);
        assert!(!technique.srpg10_tint);

        config.visual_style = deadsync_config::theme::VisualStyle::Srpg9;
        config.srpg_variant = deadsync_config::theme::SrpgVariant::Srpg10;
        config.machine_bar_color = deadsync_config::theme::MachineBarColor::Colored;
        config.theme_color = 4;
        config.machine_font = deadsync_config::theme::MachineFont::Mega;
        let srpg10 = SimplyLoveVisualPolicyView::from_config(&config);
        assert_eq!(srpg10.background, VisualBackgroundView::Srpg);
        assert_eq!(
            srpg10.assets.shared_background,
            visual_styles::for_style_and_variant(config.visual_style, config.srpg_variant)
                .shared_background
        );
        assert_eq!(
            srpg10.screen_bar,
            ScreenBarBackgroundView::Colored(color::srpg10_rgba(4))
        );
        assert!(srpg10.srpg10_tint);
        assert_eq!(srpg10.machine_font, deadsync_config::theme::MachineFont::Mega);
        assert_eq!(
            srpg10.title_logo_texture_key,
            Some(visual_styles::SRPG10_TITLE_LOGO)
        );
    }

    #[test]
    fn ecs15_visual_policy_uses_curtains_logo_and_technique_defaults() {
        let mut config = deadsync_config::app_config::Config {
            visual_style: deadsync_config::theme::VisualStyle::Srpg9,
            srpg_variant: deadsync_config::theme::SrpgVariant::Ecs15,
            ..Default::default()
        };
        let policy = SimplyLoveVisualPolicyView::from_config(&config);
        assert_eq!(policy.background, VisualBackgroundView::Ecs15);
        assert_eq!(policy.assets, &visual_styles::ECS15_ASSETS);
        assert_eq!(
            policy.title_logo_texture_key,
            Some(visual_styles::ECS15_TITLE_LOGO)
        );
        assert_eq!(
            policy.screen_bar,
            ScreenBarBackgroundView::Transparent
        );
        assert!(!policy.srpg10_tint);
        assert!(policy.background_video(true).is_none());
        config.machine_bar_color = deadsync_config::theme::MachineBarColor::Colored;
        assert_eq!(
            SimplyLoveVisualPolicyView::from_config(&config).screen_bar,
            ScreenBarBackgroundView::Colored(color::decorative_rgba(config.theme_color))
        );
        config.visual_style = deadsync_config::theme::VisualStyle::Hearts;
        assert_eq!(
            SimplyLoveVisualPolicyView::from_config(&config).background,
            VisualBackgroundView::Tiled
        );
        assert!(
            SimplyLoveVisualPolicyView::from_config(&config)
                .title_logo_texture_key
                .is_none()
        );
    }
}
