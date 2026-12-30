use crate::SimplyLoveEffect as ThemeEffect;
use crate::act;
use crate::color;
use crate::fonts::machine_font_key;
use crate::i18n::{tr, tr_fmt, tr_fmt_into};
#[cfg(test)]
use crate::screens::Screen;
use crate::screens::components::gameplay::score_counter::{
    ScoreCounterCache, ScoreCounterParams, prewarm_score_counter_layout, score_comparison_enabled,
    score_leader_alphas,
};
use crate::screens::components::gameplay::{
    FRAME_TEXT_BPM, FRAME_TEXT_COUNTDOWN_BASE, FRAME_TEXT_EDIT_MEASURE_BASE, FRAME_TEXT_GOLF_BASE, FRAME_TEXT_LIFE_BASE,
    FRAME_TEXT_VERTEX_BUFFERS, gameplay_stats, golf, notefield, step_stats_gifs,
};
use crate::screens::components::shared::density::{self, ScrollingDensityHist};
use crate::screens::components::shared::heart_rate;
pub use crate::screens::components::shared::heart_rate::{HeartRatePlayerView, HeartRateView};
use crate::screens::components::shared::screen_bar::{self, AvatarParams, ScreenBarParams};
use crate::screens::components::shared::{gs_scorebox, lobby_hud};
use crate::views::{GameplayInitView, GameplayRuntimeView};
use crate::visual_styles;
#[cfg(test)]
use deadlib_assets::AssetManager;
use deadlib_assets::AssetView;
use deadlib_present::actors::{
    Actor, InlineText, RetainedActorFrame, SizeSpec, TextAlign, TextContent,
};
use deadlib_present::cache::{TextCache, cached_text, text_cache_with_capacity};
use deadlib_present::compose::{
    ComposeScratch, TextLayoutCache, prewarm_prepared_inline_text_slot,
};
use deadlib_present::font;
use deadlib_present::space::widescale;
use deadlib_present::space::{
    is_wide, screen_center_x, screen_center_y, screen_height, screen_width,
};
use deadlib_render_core::{BlendMode, MeshVertex};
pub use deadsync_assets::gameplay_noteskin::{GameplayNoteskinAssets, gameplay_noteskin_assets};
pub use deadsync_assets::gameplay_stage::GameplayCoreState;
use deadsync_assets::gameplay_stage::{
    ActiveGameplayStage, GameplayHost, GameplayStageAssets, GameplayStageInput,
    GameplayStagePresenter, PreparedGameplaySongLua, PreparedGameplayStage,
    attach_prepared_song_lua, prepare_gameplay_stage,
};
use deadsync_assets::noteskin;
use deadsync_chart::{ChartData, GameplayChartData, SongData};
use deadsync_core::input::MAX_PLAYERS;
use deadsync_core::song_time::song_time_ns_to_seconds;
use deadsync_gameplay::{
    AUTOSYNC_OFFSET_SAMPLE_COUNT, AutosyncMode, CourseDisplayCarry, CourseDisplayTiming,
    CourseDisplayTotals, CourseLifeConfig, ExitTransitionKind,
    FantasticWindowOptions, GameplayAction, GameplayAudioSnapshot, GameplayConfig,
    GameplaySession, GameplayViewport, HoldToExitKey, LeadInTiming, RECEPTOR_Y_OFFSET_FROM_CENTER,
    RECEPTOR_Y_OFFSET_FROM_CENTER_REVERSE, ReplayInputEdge, ReplayOffsetSnapshot,
    autosync_mode_status_line, blue_fantastic_window_ms,
    exit_transition_alpha, scroll_receptor_y,
};
use deadsync_input::InputEvent;
use deadsync_notefield::{BrokenRunLookup, ModelMeshCache, StreamProgressLookup};
use deadsync_online::gameplay_lobby::{
    self, GameplayLobbyAction, GameplayLobbyHost, GameplayLobbyInput, GameplayLobbySession,
};
use deadsync_online::lobbies as lobby_data;
use deadsync_profile as profile_data;
use deadsync_profile_gameplay::{
    GameplayProfile, profile_side_from_gameplay,
    score_display_mode_from_profile, scroll_effects_from_option,
};
use deadsync_rules::scroll::ScrollSpeedSetting;
use deadsync_score as score_data;
use deadsync_song_lua::gameplay_presentation::{
    FieldHudBuffers, FieldPresentation, FramePresentationContext, GameplayFrameBuffers,
    GameplayFramePresenter, SongFrameContent, compose_stage_frame,
};
use deadsync_song_lua::gameplay_session::{self, SongLuaGameplayHost, SongLuaGameplaySession};
use deadsync_song_lua::playback::song_meter_progress;
use deadsync_theme::FontRole;
use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Selects the entry cue during song preparation, including indexed restarts.
#[must_use]
pub fn replay_status_text(name: &str, score_10000: f64) -> Arc<str> {
    Arc::from(format!("Autoplay - {name} {:.2}%", score_10000 / 100.0))
}

impl crate::SimplyLoveTheme {
    pub fn prepare_gameplay_presentation(prepared: &mut PreparedGameplayStage) {
        prepared.configure_density_graph(crate::step_stats::density_graph_layout);
    }

    pub fn build_gameplay_presentation(
        stage: &ActiveGameplayStage,
        assets: GameplayStageAssets,
        view: &deadsync_theme::views::GameplayStageView,
        mut init: GameplayInitView,
        scores: crate::views::GameplayScoreInitView,
    ) -> GameplayPresentation {
        use deadsync_theme::views::GameplayStageIntro;

        init.scores = scores;
        let intro = match view.intro {
            GameplayStageIntro::Song { ref event_name, .. } => {
                event_name.clone().unwrap_or_else(|| Arc::from("EVENT"))
            }
            GameplayStageIntro::Course { number, total: Some(total) } => {
                let total = total.max(1);
                Arc::from(format!("STAGE {number} / {total}"))
            }
            GameplayStageIntro::Course { number, total: None } => {
                Arc::from(format!("STAGE {number}"))
            }
            GameplayStageIntro::Restart(count) => Arc::from(format!("RESTART {count}")),
            GameplayStageIntro::Practice => Arc::from("PRACTICE MODE"),
            GameplayStageIntro::Demonstration => Arc::from(""),
        };
        let status = if matches!(view.intro, GameplayStageIntro::Practice) {
            Some(Arc::from("Practice Mode"))
        } else {
            view.replay
                .as_ref()
                .map(|replay| replay_status_text(&replay.name, replay.score_10000))
        };
        let course = view.course.as_ref().map(|course| CourseDisplayInfo {
            name: if course.title.is_empty() {
                Arc::from(super::select_course::course_title(&course.title))
            } else {
                Arc::from(course.title.as_str())
            },
        });
        let banner = view.course.as_ref().and_then(|course| course.banner_path.clone());
        let mut presentation =
            GameplayPresentation::from_stage(stage, assets, intro, status, course, banner, init);
        if let GameplayStageIntro::Song { round, .. } = view.intro {
            presentation.stage_round = round;
        }
        presentation
    }
}

const TEXT_CACHE_LIMIT: usize = 8192;
const INTRO_TEXT_SETTLE_SECONDS: f32 = 1.49; // 0.5 + 0.66 + 0.33 (SL OnCommand chain)
const INTRO_TEXT_GETWIDTH_PAD: f32 = 0.25;
const DIFFICULTY_METER_Y: f32 = 56.0;
const DIFFICULTY_METER_SIZE: f32 = 30.0;
const DEFAULT_NOTEFIELD_WIDTH: f32 = 256.0;

use deadsync_assets::gameplay_presentation::field::{TARGET_ARROW_PIXEL_SIZE, gameplay_notefield_widths};
#[cfg(test)]
use deadsync_assets::gameplay_presentation::field::notefield_layout_width;

pub use deadsync_notefield::ViewOverride as NotefieldViewOverride;

#[inline(always)]
fn player_blue_window_ms(state: &GameplayCoreState, player_idx: usize) -> f32 {
    let base = state.default_fa_plus_window_s();
    let Some(profile) = state.profiles().get(player_idx) else {
        return base * 1000.0;
    };
    blue_fantastic_window_ms(FantasticWindowOptions {
        base_fa_plus_s: base,
        custom_fantastic_window_s: profile.custom_fantastic_window.then(|| {
            f32::from(profile_data::clamp_custom_fantastic_window_ms(
                profile.custom_fantastic_window_ms,
            )) / 1000.0
        }),
        fa_plus_10ms_blue_window: profile.fa_plus_10ms_blue_window,
    })
}

/// Score opacity for Simply Love's two-player "currently winning" treatment.
/// Compare the precise normal score values rather than their formatted or
/// predictive display values, matching the upstream theme's behavior.
pub fn gameplay_score_leader_alphas(state: &impl GameplayScreenView) -> [f32; MAX_PLAYERS] {
    // Routine participants play for one shared score, so neither trails.
    if state.setup.session.play_style.is_routine() {
        return [1.0; MAX_PLAYERS];
    }
    let golf: [bool; MAX_PLAYERS] = std::array::from_fn(|i| {
        let p = &state.profiles()[i];
        p.show_golf_score
            && (p.golf_all_charts || state.presentation().golf_pars().get(state, i).is_some())
    });
    if golf.iter().any(|&enabled| enabled) {
        return if state.num_players() == 2 && golf == [true, true] {
            score_leader_alphas([
                -state.players()[0].golf_score().displayed(),
                -state.players()[1].golf_score().displayed(),
            ])
        } else {
            [1.0; MAX_PLAYERS]
        };
    }
    let show_ex_score = [
        state.profiles()[0].show_ex_score,
        state.profiles()[1].show_ex_score,
    ];
    if !score_comparison_enabled(state.num_players(), show_ex_score) {
        return [1.0; MAX_PLAYERS];
    }

    let scores = if show_ex_score[0] {
        [
            state.display_ex_score_percent(0, player_blue_window_ms(state, 0)),
            state.display_ex_score_percent(1, player_blue_window_ms(state, 1)),
        ]
    } else {
        [
            state.display_itg_score_percent(0),
            state.display_itg_score_percent(1),
        ]
    };
    score_leader_alphas(scores)
}

pub use deadsync_assets::gameplay_presentation::GameplayRenderView as ActorViewOverride;

mod hud_layout;
mod mounted;
mod render;
mod runtime;
mod smx_overlay;
mod text_format;
mod transitions;
#[cfg(test)]
mod tests;

pub use hud_layout::{init, notefield_model_cache_from_assets, visible_banner_paths};
pub use render::frame_layers;
pub use runtime::{
    handle_input, handle_input_with_device, handle_song_lua_input, heart_rate_generation,
    on_enter, on_exit, prepare_update, runtime_profile_side, set_heart_rate_view,
    set_smx_sensor_pad_view, smx_sensor_pad_view, sync_lobby_runtime_view,
    sync_music_rate_text, sync_runtime_view, toggle_lobby_hud, update, update_with_input,
    uses_live_lobby_runtime,
};
pub(crate) use runtime::song_lua_transition_screen;
pub use text_format::{prewarm_compose_storage, prewarm_text_layout};
pub use transitions::{begin_background_transition, in_transition, out_transition, push_song_lua_out};

use hud_layout::*;
use runtime::{shows_life_warning, update_life_meter_visuals};
use smx_overlay::{push_smx_pad_input_display, push_smx_sensor_display};
#[cfg(test)]
use smx_overlay::{SMX_SENSOR_VALUE_COLOR, SMX_SENSOR_VALUE_IDLE_COLOR, smx_sensor_value_content};
use text_format::*;
use transitions::{gameplay_header_rgba, in_transition_for, push_song_lua_fade};
use deadsync_assets::gameplay_presentation::background::{GameplayBackground, custom_gameplay_backdrop_enabled, push_background};
#[cfg(test)]
use deadsync_assets::gameplay_presentation::background::push_custom_gameplay_backdrop;
#[derive(Clone, Debug)]
pub struct CourseDisplayInfo {
    pub name: Arc<str>,
}

// Simply Love ScreenGameplay in/default.lua keeps intro cover actors alive for 2.0s.
const TRANSITION_IN_DURATION: f32 = deadsync_gameplay::GAMEPLAY_ENTRY_TRANSITION_SECONDS;
/// SL/zmod parity: when re-entering Gameplay as a restart, skip the splode +
/// stage-text in-transition (`ScreenGameplay in/default.lua` calls
/// `Hide` immediately when `SL.Global.GameplayReloadCheck` is true). Use a
/// short fade-from-black so the new gameplay frame doesn't pop in.
pub const TRANSITION_IN_RESTART_DURATION: f32 = deadsync_gameplay::GAMEPLAY_RESTART_TRANSITION_SECONDS;
/// Duration of the black-to-transparent fade that ends the in-transition.
/// The black holds solid for (`TRANSITION_IN_DURATION` - this), then lifts over this window.
pub const TRANSITION_IN_BLACK_FADE_DURATION: f32 = 0.6;
// The cover follows the game-owned song exit clock.
pub const TRANSITION_OUT_DELAY: f32 = gameplay_session::SONG_LUA_OUT_DELAY;
pub const TRANSITION_OUT_FADE_DURATION: f32 = gameplay_session::SONG_LUA_OUT_FADE_DURATION;
const TRANSITION_OUT_DURATION: f32 = gameplay_session::GAMEPLAY_EXIT_TRANSITION_SECONDS;

pub struct DensityGraphRenderState {
    pub(crate) histogram: [Option<ScrollingDensityHist>; MAX_PLAYERS],
    pub(crate) life_mesh: [deadlib_present::line::ScrollingLineMesh; MAX_PLAYERS],
    pub(crate) life_mesh_offset: [f32; MAX_PLAYERS],
    pub top_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS],
}

impl DensityGraphRenderState {
    fn from_gameplay(state: &GameplayCoreState) -> Self {
        let graph = state.density_graph_view();
        let top_mesh: [Option<Arc<[MeshVertex]>>; MAX_PLAYERS] = std::array::from_fn(|player| {
            let graph_w = graph.top_w[player];
            let graph_h = graph.top_mesh_h(player);
            if player >= state.num_players() || graph_w <= 0.0 || graph_h <= 0.0 {
                return None;
            }

            let chart = state.charts()[player].as_ref();
            let verts = density::build_density_histogram_mesh(
                &chart.measure_nps_vec,
                chart.max_nps,
                &chart.measure_seconds_vec,
                graph.first_second,
                graph.last_second,
                graph_w,
                graph_h,
                0.0,
                graph_w,
                None,
                1.0,
            );
            if verts.is_empty() {
                None
            } else {
                Some(Arc::from(verts))
            }
        });

        let histogram = std::array::from_fn(|player| {
            if player >= state.num_players() || graph.graph_w <= 0.0 || graph.graph_h <= 0.0 {
                return None;
            }

            let chart = state.charts()[player].as_ref();
            density::build_density_histogram_cache(
                &chart.measure_nps_vec,
                chart.max_nps,
                &chart.measure_seconds_vec,
                graph.first_second,
                graph.last_second,
                graph.scaled_width,
                graph.graph_h,
                None,
                1.0,
            )
            .map(|cache| ScrollingDensityHist::new(cache, graph.graph_w, 0.0))
        });

        Self {
            histogram,
            life_mesh: std::array::from_fn(|_| Default::default()),
            life_mesh_offset: [0.0; MAX_PLAYERS],
            top_mesh,
        }
    }
}

use deadsync_theme::views::{
    GameplayBackgroundWarningView, GameplayDifficultyView, GameplayHud, GameplayHudMotion,
    GameplayLifeView, GameplayScoreView, GameplaySongMeterView, GameplayStageBadgeView,
};
pub use deadsync_theme::views::{SMX_SENSOR_PANEL_COUNT, SmxSensorPadView, SmxSensorPanelView};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GameplayStepStatsMode {
    Hidden,
    Side,
    Versus,
    Double,
}

const fn gameplay_step_stats_mode(
    play_style: profile_data::PlayStyle,
    num_cols: usize,
    p1_enabled: bool,
    p2_enabled: bool,
) -> GameplayStepStatsMode {
    let enabled = match play_style {
        profile_data::PlayStyle::Single
        | profile_data::PlayStyle::Double
        | profile_data::PlayStyle::PumpSingle
        | profile_data::PlayStyle::PumpDouble
        | profile_data::PlayStyle::Routine
        | profile_data::PlayStyle::PumpRoutine => p1_enabled,
        profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
        | profile_data::PlayStyle::Couple
        | profile_data::PlayStyle::PumpCouple => p1_enabled || p2_enabled,
    };
    if !enabled {
        return GameplayStepStatsMode::Hidden;
    }
    if num_cols <= 5 && !play_style.is_versus() {
        GameplayStepStatsMode::Side
    } else {
        match play_style {
            profile_data::PlayStyle::Versus | profile_data::PlayStyle::PumpVersus
            | profile_data::PlayStyle::Couple
            | profile_data::PlayStyle::PumpCouple => GameplayStepStatsMode::Versus,
            profile_data::PlayStyle::Double | profile_data::PlayStyle::PumpDouble
            | profile_data::PlayStyle::Routine
            | profile_data::PlayStyle::PumpRoutine => GameplayStepStatsMode::Double,
            profile_data::PlayStyle::Single | profile_data::PlayStyle::PumpSingle => {
                GameplayStepStatsMode::Hidden
            }
        }
    }
}

#[derive(Default)]
pub struct GameplayFrameScratch {
    lobby_hud_cache: lobby_hud::LobbyHudCache,
    lobby_hud_status_scratch: String,
    bpm_text: GameplayBpmTextPlan,
    score_counters: [[ScoreCounterCache; 2]; MAX_PLAYERS],
    presentation_skeleton: GameplayPresentationSkeleton,
    step_stats: gameplay_stats::StepStatsParts,
}

use deadsync_assets::gameplay_presentation::life::{LifeMeterVisual, finite_nonnegative, visible_life};
#[cfg(test)]
use deadsync_assets::gameplay_presentation::life::{
    LIFE_BOUNCE_S, LIFE_PERCENT_FADE_S, LIFE_SMOOTH_S, LifePercentVisual,
};

pub type State = GameplayHost<GameplayLobbySession, GameplayPresentation>;

pub struct GameplayPresentation {
    #[cfg(feature = "test-support")]
    pub(crate) arrow_tipsy_clock_inputs: [Option<f64>; MAX_PLAYERS],
    judgment_palettes: [deadsync_theme::color::JudgmentPalette; MAX_PLAYERS],
    /// Game-thread, song-lifetime identity for the fixed two HUD slots. Built
    /// during gameplay setup, read immutably thereafter, and dropped with the
    /// screen; there are no misses, eviction, synchronization, allocations, or
    /// per-frame maintenance.
    hud_snapshot: profile_data::GameplayHudSnapshot,
    pub density_graph: DensityGraphRenderState,
    pub step_stats_extra_resolved: [crate::step_stats_gifs::ResolvedStepStatsExtra; MAX_PLAYERS],
    pub song_full_title: Arc<str>,
    pub stage_intro_text: Arc<str>,
    stage_round: Option<usize>,
    pub hide_song_intro: bool,
    pub replay_status_text: Option<Arc<str>>,
    pub course_display_info: Option<CourseDisplayInfo>,
    pub(crate) gameplay_stats_text: gameplay_stats::GameplayStatsTextPlan,
    pub(crate) pack_label: Arc<str>,
    pub pack_banner_path: Option<PathBuf>,
    scorebox_visible: [bool; MAX_PLAYERS],
    pub scorebox_side_snapshot: [Option<score_data::CachedPlayerLeaderboardData>; MAX_PLAYERS],
    scorebox_plans: [gs_scorebox::GameplayScoreboxPlan; MAX_PLAYERS],
    itl_cmod_warning: [bool; MAX_PLAYERS],
    runtime_view: GameplayRuntimeView,
    lobby_hud_visibility: GameplayLobbyHudVisibility,
    step_stats_mode: GameplayStepStatsMode,
    pub(crate) song_banner_key: Option<Arc<str>>,
    pub(crate) pack_banner_key: Option<Arc<str>>,
    notefield_broken_run_lookup: [BrokenRunLookup; MAX_PLAYERS],
    notefield_stream_progress_lookup: [StreamProgressLookup; MAX_PLAYERS],
    /// Fixed song-lifetime width derived at screen entry from immutable noteskin
    /// geometry and profile spacing. The gameplay/render thread only reads this
    /// two-slot array; it has no misses, growth, synchronization, or eviction.
    notefield_widths: [f32; MAX_PLAYERS],
    golf_pars: golf::ChartPars,
    /// Preferred modifier text is immutable for one song. Screen entry resolves
    /// the bounded global text cache once per player; gameplay only clones the
    /// stored `Arc` while the opening banner can still be visible.
    display_mods_text: [Arc<str>; MAX_PLAYERS],
    /// Music rate is immutable for one gameplay screen. Screen entry resolves
    /// its localized label once; gameplay reads the stored `Arc` directly and
    /// skips the actor entirely for the empty 1.0x label.
    rate_text: Arc<str>,
    /// Two fixed life-text slots owned by the gameplay thread for one song.
    /// Transition prewarm resolves the complete ASCII glyph domain. A miss
    /// writes at most six stack bytes and replaces one player's last value; a
    /// hit is one quantized-key comparison. There is no synchronization,
    /// allocation, or eviction, and destruction occurs with the gameplay state
    /// at screen transition. Six byte writes are the worst-case live-frame
    /// work.
    life_percent_text: GameplayLifeTextPlan,
    /// Fixed two-player, song-lifetime presentation state for Simply Love life
    /// tweens. The gameplay thread advances it once per update and actor
    /// construction reads it without allocation, synchronization, misses,
    /// eviction, or maintenance beyond constant work per active player.
    life_meter_visuals: [LifeMeterVisual; MAX_PLAYERS],
    /// The warning animation only advances while its player's low-life cue is active.
    warning_seconds: [f32; MAX_PLAYERS],
    hud: Option<GameplayHud<Actor>>,
    /// One song-static logical width for the Stage/Event label. The game thread
    /// warms it during the transition, reads it without synchronization during
    /// gameplay, and drops it with the screen. There is no growth or eviction;
    /// a skipped transition causes at most one bounded font measurement miss.
    intro_text_width: Cell<Option<f32>>,
    notefield_judgment_assets: [notefield::ResolvedJudgmentAssets; MAX_PLAYERS],
    notefield_combo_assets: notefield::ResolvedComboMilestoneAssets,
    notefield_plans: [notefield::GameplayNotefieldPlan; MAX_PLAYERS],
    /// Practice-only immutable annotations, precompiled at entry and dropped
    /// with the screen. Empty regular-gameplay slices allocate no storage;
    /// live frames borrow text without formatting, invalidation, or growth.
    practice_timing_labels: [Box<[deadsync_notefield::TimingSegmentLabel]>; MAX_PLAYERS],
    sync_overlay_text_cache: RefCell<SyncOverlayTextCache>,
    pub background: GameplayBackground,
    smx_sensor_views: [Option<SmxSensorPadView>; 2],
    pub heart_rate_view: HeartRateView,
    heart_rate_generation: (u64, u64),
    pub(crate) heart_rate_text: heart_rate::HeartRateTextPlan,
    // Time banked toward the next shell-owned sensor refresh. Seeded to fire on
    // the first frame.
    pub frame_scratch: Option<Box<GameplayFrameScratch>>,
}

/// Read-only access shared by gameplay rendering and screen prewarm.
pub trait GameplayScreenView: Deref<Target = ActiveGameplayStage> {
    fn presentation(&self) -> &GameplayPresentation;
    fn lobby(&self) -> &GameplayLobbySession;
}

struct GameplayPresenter<'a> {
    stage: &'a ActiveGameplayStage,
    lobby: &'a GameplayLobbySession,
    presentation: &'a GameplayPresentation,
}

impl Deref for GameplayPresenter<'_> {
    type Target = ActiveGameplayStage;

    fn deref(&self) -> &Self::Target {
        self.stage
    }
}

impl GameplayScreenView for GameplayPresenter<'_> {
    fn presentation(&self) -> &GameplayPresentation {
        self.presentation
    }

    fn lobby(&self) -> &GameplayLobbySession {
        self.lobby
    }
}

impl GameplayScreenView for State {
    fn presentation(&self) -> &GameplayPresentation {
        &self.presentation
    }

    fn lobby(&self) -> &GameplayLobbySession {
        &self.lobby_session
    }
}

const STATIC_FILTER: usize = 0;
const STATIC_HEADER: usize = 1;
const STATIC_DIFFICULTY_P1: usize = 2;
const STATIC_DIFFICULTY_P2: usize = 3;
const STATIC_SONG_METER: usize = 4;
const STATIC_LIFE_P1: usize = 5;
const STATIC_LIFE_P2: usize = 6;
const STATIC_FOOTER: usize = 7;
const STATIC_NPS_P1: usize = 8;
const STATIC_NPS_P2: usize = 9;
const STATIC_FRAGMENT_COUNT: usize = 10;
const TOP_SCREEN_HUD_Z: i16 = 2101;

/// Fixed song-static gameplay presentation fragments.
///
/// Owner/thread model: gameplay `State`, used only by the game/render frame
/// loop. Lifetime/capacity: ten fixed slots for one song. Warmup: all visible
/// slots are built during the existing gameplay transition prewarm. A hit emits
/// one compact retained-frame wrapper; a miss builds that immutable slot once.
/// There is no eviction, scan, or live-frame pruning. Screen-size changes clear
/// the fixed slots because their absolute layout is no longer valid; normal
/// destruction occurs with gameplay state. Composition exposes retained-frame
/// hit/miss/saturation counters. Worst-case live work is one slot rebuild after
/// an external resize; steady gameplay only clones one `Arc` per visible slot.
#[derive(Default)]
struct GameplayPresentationSkeleton {
    screen_size: [u32; 2],
    initialized: bool,
    frames: [Option<Arc<RetainedActorFrame>>; STATIC_FRAGMENT_COUNT],
}

impl GameplayPresentationSkeleton {
    fn prepare(&mut self) {
        let screen_size = [screen_width().to_bits(), screen_height().to_bits()];
        if self.initialized && self.screen_size == screen_size {
            return;
        }
        self.screen_size = screen_size;
        self.initialized = true;
        self.frames.fill(None);
    }

    fn push(&mut self, slot: usize, out: &mut Vec<Actor>, build: impl FnOnce(&mut Vec<Actor>)) {
        let frame = self.frames[slot].get_or_insert_with(|| {
            let mut children = Vec::new();
            build(&mut children);
            Arc::new(RetainedActorFrame::new(children))
        });
        out.push(RetainedActorFrame::actor(frame));
    }
}

#[must_use]
pub fn from_gameplay(
    gameplay: GameplayCoreState,
    noteskin_assets: GameplayNoteskinAssets,
) -> State {
    present_stage(
        PreparedGameplayStage::from_gameplay(gameplay, noteskin_assets),
        Arc::from("EVENT"),
        None,
        None,
        None,
        GameplayInitView::default(),
    )
}

pub fn present_stage(
    mut prepared: PreparedGameplayStage,
    stage_intro_text: Arc<str>,
    replay_status_text: Option<Arc<str>>,
    course_display_info: Option<CourseDisplayInfo>,
    course_banner_path: Option<PathBuf>,
    init_view: GameplayInitView,
) -> State {
    prepared.configure_density_graph(crate::step_stats::density_graph_layout);
    let (stage, assets) = prepared.into_parts();
    from_stage(
        stage,
        assets,
        stage_intro_text,
        replay_status_text,
        course_display_info,
        course_banner_path,
        init_view,
    )
}

pub fn from_stage(
    stage: ActiveGameplayStage,
    assets: GameplayStageAssets,
    stage_intro_text: Arc<str>,
    replay_status_text: Option<Arc<str>>,
    course_display_info: Option<CourseDisplayInfo>,
    course_banner_path: Option<PathBuf>,
    init_view: GameplayInitView,
) -> State {
    let pack_group = assets.score_pack_group(
        course_display_info.as_ref().map(|course| &course.name),
    );
    let runtime = &init_view.runtime;
    let lobby_session = GameplayLobbySession::new(
        Default::default(),
        runtime.joined,
        runtime.player_side,
    );
    let presentation = GameplayPresentation::from_stage(
        &stage,
        assets,
        stage_intro_text,
        replay_status_text,
        course_display_info,
        course_banner_path,
        init_view,
    );
    State {
        stage,
        lobby_session,
        pack_group,
        score_refresh: Default::default(),
        presentation,
    }
}

impl GameplayPresentation {
    /// Borrow the life animation cache for a game-owned update.
    pub fn life_meter_update(&mut self) -> impl FnOnce(&GameplayCoreState, f32) + '_ {
        let visuals = &mut self.life_meter_visuals;
        let warning = self
            .hud
            .as_ref()
            .map(|hud| (hud.danger_threshold, &mut self.warning_seconds));
        move |game, delta| update_life_meter_visuals(game, visuals, warning, delta)
    }

    #[cfg(feature = "test-support")]
    pub fn set_notefield_tipsy_clock_inputs(&mut self, tipsy: [Option<f64>; MAX_PLAYERS]) {
        assert!(
            tipsy.iter().flatten().all(|time| time.is_finite() && *time >= 0.0),
            "native ArrowEffects clocks must be finite and nonnegative"
        );
        self.arrow_tipsy_clock_inputs = tipsy;
    }

    pub fn set_itl_cmod_warning(&mut self, warnings: [bool; MAX_PLAYERS]) {
        self.itl_cmod_warning = warnings;
    }

    pub(crate) fn set_practice_timing_labels(
        &mut self,
        labels: [Box<[deadsync_notefield::TimingSegmentLabel]>; MAX_PLAYERS],
    ) {
        self.practice_timing_labels = labels;
    }

    /// Prepare the HUD for a stage supplied by the game host.
    pub fn from_stage(
        stage: &ActiveGameplayStage,
        assets: GameplayStageAssets,
        stage_intro_text: Arc<str>,
        replay_status_text: Option<Arc<str>>,
        course_display_info: Option<CourseDisplayInfo>,
        course_banner_path: Option<PathBuf>,
        init_view: GameplayInitView,
    ) -> Self {
        let GameplayStageAssets {
            hide_song_intro,
            pack_group,
            pack_banner_path,
        } = assets;
        let pack_label = course_display_info
            .as_ref()
            .map_or(pack_group, |course| Arc::clone(&course.name));
        let pack_banner_path = if course_display_info.is_some() {
            course_banner_path
        } else {
            pack_banner_path
        };
        let GameplayInitView {
            runtime: runtime_view,
            hud: hud_snapshot,
            judgment_palettes,
            scores,
        } = init_view;
        let gameplay = &stage.gameplay;
        let noteskin_assets = &stage.noteskin_assets;
        let scorebox_visible = scores.scorebox_visible;
        let scorebox_side_snapshot = scores.scorebox_snapshots;
        let density_graph = DensityGraphRenderState::from_gameplay(gameplay);
        let step_stats_profiles =
            std::array::from_fn(|player| gameplay.profiles()[player].0.clone());
        let step_stats_extra_resolved =
            step_stats_gifs::resolve_random_extras(&step_stats_profiles);
        let gameplay_stats_text = gameplay_stats::GameplayStatsTextPlan::from_gameplay(
            gameplay,
            course_display_info.is_some(),
        );
        let notefield_judgment_assets = std::array::from_fn(|player| {
            notefield::ResolvedJudgmentAssets::from_profile(&step_stats_profiles[player])
        });
        let notefield_combo_assets = notefield::ResolvedComboMilestoneAssets::new();
        let notefield_plans = std::array::from_fn(|player| {
            notefield::gameplay_notefield_plan(
                &step_stats_profiles[player],
                &notefield_judgment_assets[player],
                gameplay.player_blue_window_ms(player) / 1000.0,
                judgment_palettes[player],
            )
        });
        let scorebox_plans = std::array::from_fn(|side| {
            gs_scorebox::GameplayScoreboxPlan::new_with_palette(
                scorebox_side_snapshot[side].as_ref(),
                scorebox_visible[side],
                runtime_view.policy.scorebox_pane_filter,
                judgment_palettes[side],
            )
        });
        let song = gameplay.song();
        let song_full_title: Arc<str> =
            Arc::from(song.display_full_title(runtime_view.policy.translated_titles));
        let song_banner_key = song
            .banner_path
            .as_deref()
            .map(deadlib_assets::media_path_key);
        let pack_banner_key = pack_banner_path
            .as_deref()
            .map(deadlib_assets::media_path_key);
        let notefield_broken_run_lookup = std::array::from_fn(|player| {
            BrokenRunLookup::new(gameplay.measure_counter_segments(player))
        });
        let notefield_stream_progress_lookup = std::array::from_fn(|player| {
            StreamProgressLookup::new(gameplay.mini_indicator_stream_segments(player))
        });
        let notefield_widths = gameplay_notefield_widths(gameplay, noteskin_assets);
        let display_mods_text =
            std::array::from_fn(|player| notefield::preferred_mods_text(gameplay, player));
        let rate_text = cached_rate_text(gameplay.music_rate());
        let bpm_text = GameplayBpmTextPlan::new(
            display_bpm(gameplay.current_bpm_display(), gameplay.music_rate()),
            runtime_view.policy.show_bpm_decimal,
        );
        let life_percent_text = GameplayLifeTextPlan::new();
        let life_meter_visuals = std::array::from_fn(|player| {
            let player = &gameplay.players()[player];
            LifeMeterVisual::new(player.life, player.is_failing || player.life <= 0.0)
        });
        notefield::prewarm_hud_actor_resources(
            stage.actor_resources(),
            step_stats_profiles.each_ref(),
            gameplay.num_players(),
        );
        for assets in notefield_judgment_assets
            .iter()
            .take(gameplay.num_players())
        {
            assets.prewarm();
        }
        let frame_scratch = GameplayFrameScratch {
            lobby_hud_cache: lobby_hud::LobbyHudCache::default(),
            lobby_hud_status_scratch: String::with_capacity(128),
            bpm_text,
            score_counters: Default::default(),
            presentation_skeleton: GameplayPresentationSkeleton::default(),
            step_stats: gameplay_stats::StepStatsParts::default(),
        };
        let step_stats_mode = gameplay_step_stats_mode(
            hud_snapshot.play_style,
            gameplay.num_cols(),
            !step_stats_profiles[0].step_statistics.is_empty(),
            !step_stats_profiles[1].step_statistics.is_empty(),
        );
        Self {
            #[cfg(feature = "test-support")]
            arrow_tipsy_clock_inputs: [None; MAX_PLAYERS],
            judgment_palettes,
            hud_snapshot,
            density_graph,
            step_stats_extra_resolved,
            song_full_title,
            stage_intro_text,
            stage_round: None,
            hide_song_intro,
            replay_status_text,
            course_display_info,
            gameplay_stats_text,
            pack_label,
            pack_banner_path,
            scorebox_visible,
            scorebox_side_snapshot,
            scorebox_plans,
            itl_cmod_warning: [false; MAX_PLAYERS],
            lobby_hud_visibility: GameplayLobbyHudVisibility::default(),
            runtime_view,
            step_stats_mode,
            song_banner_key,
            pack_banner_key,
            notefield_broken_run_lookup,
            notefield_stream_progress_lookup,
            notefield_widths,
            golf_pars: golf::ChartPars::default(),
            display_mods_text,
            rate_text,
            life_percent_text,
            life_meter_visuals,
            warning_seconds: [0.0; MAX_PLAYERS],
            hud: None,
            intro_text_width: Cell::new(None),
            notefield_judgment_assets,
            notefield_combo_assets,
            notefield_plans,
            practice_timing_labels: std::array::from_fn(|_| Box::default()),
            sync_overlay_text_cache: RefCell::new(SyncOverlayTextCache::default()),
            background: GameplayBackground::new(stage),
            smx_sensor_views: [None, None],
            heart_rate_view: HeartRateView::default(),
            heart_rate_generation: (u64::MAX, u64::MAX),
            heart_rate_text: heart_rate::HeartRateTextPlan::default(),
            frame_scratch: Some(Box::new(frame_scratch)),
        }
    }

    #[inline(always)]
    pub(crate) const fn notefield_judgment_assets(
        &self,
        player_idx: usize,
    ) -> &notefield::ResolvedJudgmentAssets {
        &self.notefield_judgment_assets[player_idx]
    }

    #[inline(always)]
    pub(crate) const fn notefield_plan(
        &self,
        player_idx: usize,
    ) -> &notefield::GameplayNotefieldPlan {
        &self.notefield_plans[player_idx]
    }

    pub fn compose_frame(
        &mut self,
        stage: &ActiveGameplayStage,
        lobby: &GameplayLobbySession,
        song: &mut deadsync_song_lua::playback::FrameScratch,
        actors: &mut Vec<Actor>,
        context: FramePresentationContext<
            '_,
            ActorViewOverride,
            crate::views::SimplyLoveVisualPolicyView,
        >,
        song_content: SongFrameContent,
    ) -> deadsync_song_lua::playback::GameplayActorSegments {
        let mut presentation = self.frame_scratch.take().expect("theme frame scratch");
        let segments = compose_stage_frame(
            actors,
            stage,
            &GameplayPresenter {
                stage,
                lobby,
                presentation: self,
            },
            GameplayFrameBuffers {
                song,
                presentation: &mut presentation,
            },
            context,
            song_content,
        );
        self.frame_scratch = Some(presentation);
        segments
    }

    pub const fn machine_font(&self) -> deadsync_config::theme::MachineFont {
        self.runtime_view.policy.machine_font
    }

    pub fn set_hud(&mut self, hud: GameplayHud<Actor>) {
        for plan in &mut self.notefield_plans {
            plan.install_feedback(hud.field_feedback, hud.default_tap_atlas, hud.default_hold_atlas);
        }
        self.hud = Some(hud);
        if let Some(scratch) = &mut self.frame_scratch {
            // A replacement HUD also replaces fragments retained during prewarm.
            scratch.presentation_skeleton.initialized = false;
        }
    }

    pub const fn has_hud(&self) -> bool {
        self.hud.is_some()
    }

    pub fn prewarm_combo_milestones(&self, visual_policy: crate::views::SimplyLoveVisualPolicyView) {
        self.notefield_combo_assets.prewarm(&visual_policy.assets.effects);
    }

    pub(crate) const fn scorebox_plan(&self, side: usize) -> &gs_scorebox::GameplayScoreboxPlan {
        &self.scorebox_plans[side]
    }

    pub(crate) const fn golf_pars(&self) -> &golf::ChartPars {
        &self.golf_pars
    }

    pub fn judgment_palette(&self, player: usize) -> deadsync_theme::color::JudgmentPalette {
        self.judgment_palettes[player.min(MAX_PLAYERS - 1)]
    }

    #[inline(always)]
    fn notefield_width(&self, player: usize) -> f32 {
        self.notefield_widths
            .get(player)
            .copied()
            .unwrap_or(DEFAULT_NOTEFIELD_WIDTH)
    }
}

pub fn compose_frame(
    state: &mut State,
    actors: &mut Vec<Actor>,
    context: FramePresentationContext<
        '_,
        ActorViewOverride,
        crate::views::SimplyLoveVisualPolicyView,
    >,
    song_content: SongFrameContent,
) -> deadsync_song_lua::playback::GameplayActorSegments {
    state.compose_gameplay_frame(actors, context, song_content)
}

impl GameplayStagePresenter<GameplayLobbySession> for GameplayPresentation {
    type View = ActorViewOverride;
    type Policy = crate::views::SimplyLoveVisualPolicyView;

    fn compose_stage_frame(
        &mut self,
        stage: &ActiveGameplayStage,
        lobby: &GameplayLobbySession,
        song: &mut deadsync_song_lua::playback::FrameScratch,
        actors: &mut Vec<Actor>,
        context: FramePresentationContext<'_, Self::View, Self::Policy>,
        content: SongFrameContent,
    ) -> deadsync_song_lua::playback::GameplayActorSegments {
        self.compose_frame(stage, lobby, song, actors, context, content)
    }

    fn append_song_lua_exit(&self, actors: &mut Vec<Actor>, fade_progress: f32) {
        push_song_lua_fade(actors, fade_progress);
    }
}

impl deadsync_theme::views::GameplayLivePresentation<GameplayCoreState> for GameplayPresentation {
    fn update_gameplay_visuals(&mut self, game: &GameplayCoreState, delta_time: f32) {
        self.life_meter_update()(game, delta_time);
    }

    fn sync_leaderboards(&mut self, updates: [Option<score_data::CachedPlayerLeaderboardData>; MAX_PLAYERS]) {
        GameplayPresentation::sync_scoreboxes(self, updates);
    }

    fn sync_itl_cmod_warning(&mut self, warnings: [bool; MAX_PLAYERS]) {
        self.set_itl_cmod_warning(warnings);
    }

    fn toggle_lobby_hud(&mut self) {
        self.lobby_hud_visibility.toggle();
    }

    fn sync_smx_sensors(&mut self, views: [Option<SmxSensorPadView>; MAX_PLAYERS]) {
        self.smx_sensor_views = views;
    }

    fn sync_heart_rate(&mut self, generation: (u64, u64), view: HeartRateView) {
        self.heart_rate_text.sync(view);
        self.heart_rate_view = view;
        self.heart_rate_generation = generation;
    }
}

pub fn twitch_chat_layout(state: &impl GameplayScreenView) -> deadsync_theme::views::GameplayChatLayout {
    let style = state.presentation().hud_snapshot.play_style;
    let p2 = state.presentation().hud_snapshot.player_side == profile_data::PlayerSide::P2;
    let centered = style.is_double() || state.presentation().runtime_view.policy.center_single_notefield;
    let sign = if p2 { 1.0 } else { -1.0 };
    let w = screen_width();
    let center = w * 0.5
        + if centered {
            0.0
        } else {
            sign * w.clamp(640.0, 854.0) * 0.25
        }
        + sign * state.profiles()[0].note_field_offset_x.clamp(0, 50) as f32;
    let half_width = state.presentation().notefield_width(0) * state.field_zoom_for_player(0) * 0.5;
    deadsync_theme::views::GameplayChatLayout {
        two_players: state.num_players() > 1,
        p2,
        centered,
        field_left: center - half_width,
        field_right: center + half_width,
        statistics: state.presentation().step_stats_mode != GameplayStepStatsMode::Hidden,
    }
}

impl GameplayFramePresenter for GameplayPresenter<'_> {
    type Profile = GameplayProfile;
    type Slot = noteskin::SpriteSlot;
    type View = ActorViewOverride;
    type Policy = crate::views::SimplyLoveVisualPolicyView;
    type Scratch = Box<GameplayFrameScratch>;

    fn draw_layers<'a>(
        &'a self,
        scratch: &'a mut Self::Scratch,
        context: FramePresentationContext<'a, Self::View, Self::Policy>,
    ) -> impl FnMut(
        deadsync_song_lua::playback::ScreenLayer,
        &mut Vec<Actor>,
        deadsync_song_lua::playback::FieldLayout,
    ) + 'a {
        frame_layers(self, scratch, context.assets, context.view, context.policy)
    }

    fn field_presentation(
        &self,
        _context: FramePresentationContext<'_, Self::View, Self::Policy>,
        player: usize,
    ) -> FieldPresentation<'_> {
        let plan = self.presentation.notefield_plan(player);
        FieldPresentation {
            hud_style: &plan.hud_style,
            hud_options: plan.options,
            center_one_player: self.presentation.runtime_view.policy.center_single_notefield,
            timing_labels: &self.presentation.practice_timing_labels[player],
            edit_measure_text_slot_base: FRAME_TEXT_EDIT_MEASURE_BASE
                + player as u8 * deadsync_notefield::EDIT_MEASURE_TEXT_SLOTS_PER_PLAYER,
            countdown_font: plan.small_combo_font,
            countdown_text_slot: FRAME_TEXT_COUNTDOWN_BASE
                + player as u8 * deadsync_notefield::COLUMN_COUNTDOWN_SLOTS_PER_PLAYER,
        }
    }

    #[cfg(feature = "test-support")]
    fn arrow_tipsy_clock_input(&self, player: usize) -> Option<f64> {
        self.presentation.arrow_tipsy_clock_inputs[player]
    }

    fn draw_field_hud(
        &self,
        context: FramePresentationContext<'_, Self::View, Self::Policy>,
        gameplay: &GameplayCoreState,
        frame: &deadsync_song_lua::playback::FieldFrame<'_>,
        request: &deadsync_notefield::NotefieldComposeRequest<'_, Self::Slot>,
        prepared: &deadsync_notefield::PreparedNotefield<'_, Self::Slot>,
        buffers: FieldHudBuffers<'_>,
    ) -> deadsync_notefield::NotefieldHudComposeResult {
        let player = frame.player;
        notefield::compose_hud(
            gameplay,
            self.presentation.notefield_judgment_assets(player),
            &self.presentation.notefield_combo_assets,
            self.presentation.notefield_plan(player),
            frame,
            request,
            prepared,
            &context.policy.assets.effects,
            context.assets.texture_context(),
            &self.presentation.notefield_broken_run_lookup[player],
            &self.presentation.notefield_stream_progress_lookup[player],
            self.presentation.itl_cmod_warning[player],
            &self.presentation.display_mods_text[player],
            buffers,
        )
    }
}

struct GameplayEffects<'a>(&'a mut State);

impl GameplayLobbyHost for GameplayEffects<'_> {
    type Profile = GameplayProfile;
    type OverlayActor = <Self as SongLuaGameplayHost>::OverlayActor;
    type CapturedActor = <Self as SongLuaGameplayHost>::CapturedActor;
    type StateDelta = <Self as SongLuaGameplayHost>::StateDelta;
    type Effect = ThemeEffect;

    fn lobby_parts(&mut self) -> (&mut GameplayCoreState, &mut GameplayLobbySession) {
        let (stage, lobby) = self.0.stage_and_lobby();
        (&mut stage.gameplay, lobby)
    }

    fn lobby_session(&self) -> &GameplayLobbySession {
        &self.0.lobby_session
    }

    fn lobby_effect(action: GameplayLobbyAction) -> ThemeEffect {
        let request = match action {
            GameplayLobbyAction::Disconnect => crate::SimplyLoveLobbyRequest::Disconnect,
            GameplayLobbyAction::UpdateMachineStats {
                p1_ready,
                p2_ready,
                p1_stats,
                p2_stats,
            } => crate::SimplyLoveLobbyRequest::UpdateMachineStats {
                screen_name: gameplay_lobby::GAMEPLAY_SCREEN_NAME,
                p1_ready,
                p2_ready,
                p1_stats,
                p2_stats,
            },
        };
        crate::effects::lobby(request)
    }
}

impl SongLuaGameplayHost for GameplayEffects<'_> {
    type Profile = GameplayProfile;
    type OverlayActor = deadsync_song_lua::SongLuaOverlayActor<
        deadsync_song_lua::SongLuaOverlayKind<
            noteskin::SpriteSlot,
            deadlib_render_core::TexturedMeshVertex,
            deadlib_present::actors::TextAttribute,
        >,
    >;
    type CapturedActor = deadsync_song_lua::SongLuaCapturedActor;
    type StateDelta = deadsync_song_lua::gameplay::SongLuaRuntimeOverlayStateDelta;
    type Effect = ThemeEffect;

    fn gameplay_parts(&mut self) -> (&mut GameplayCoreState, &mut SongLuaGameplaySession) {
        (&mut self.0.stage.gameplay, &mut self.0.stage.song_lua)
    }

    fn update_gameplay_visuals(&mut self, delta_time: f32) {
        self.0.presentation.life_meter_update()(&self.0.stage.gameplay, delta_time);
    }

    fn gameplay_effect(action: GameplayAction) -> ThemeEffect {
        match action {
            GameplayAction::None => ThemeEffect::None,
            action => ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::GameplayAction(action)),
        }
    }

    fn reload_song_lua_effect() -> ThemeEffect {
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::ReloadSongLua)
    }

    fn next_screen_effect(name: Option<&str>) -> Result<ThemeEffect, String> {
        let destination = song_lua_transition_screen(name)?;
        Ok(ThemeEffect::NavigateNoFade(destination))
    }
}

