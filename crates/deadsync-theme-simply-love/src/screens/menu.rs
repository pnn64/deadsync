use crate::act;
use crate::fonts::machine_font_key;
use crate::i18n;
use crate::i18n::{tr, tr_fmt};
use deadsync_theme::FontRole;
use deadsync_theme::{ThemeInputResult, TransitionState, UiCue};
use deadsync_theme::main_menu::{MainMenuFrame, MainMenuItem, MainMenuPhase, ThemeMainMenu, main_menu_items};

use crate::color;
use crate::screens::Screen;
use crate::screens::components::menu::logo::{self, LogoParams};
use crate::screens::components::shared::{screen_bar, transitions, visual_style_bg};
use crate::screens::input as screen_input;
use crate::views::{
    MainMenuArrowCloudError, MainMenuArrowCloudStatus, MainMenuGrooveError, MainMenuGrooveStatus,
    MainMenuRuntimeView,
};
use deadlib_platform::input::KeyCode;
use deadlib_platform::input::RawKeyboardEvent;
use deadlib_present::actors::{Actor, TextAlign};
use deadsync_input::{InputEvent, VirtualAction};
use std::cell::RefCell;
use std::sync::Arc;

use deadlib_present::space::{screen_center_x, screen_center_y, screen_height, screen_width};

type ThemeEffect<R> = deadsync_theme::ThemeEffect<Screen, R>;

/* ---------------------------- transitions ---------------------------- */
const TRANSITION_IN_DURATION: f32 = 0.5;
const TRANSITION_OUT_DURATION: f32 = 1.0;
const BRAND_EXIT_DURATION: f32 = 0.65;
const LOGO_SHADOW_EXIT_DURATION: f32 = 0.5;
const SECONDARY_ENTRY_DELAY: f32 = 0.2;
const SECONDARY_ENTRY_DURATION: f32 = 0.4;
// Graphics/ScreenTitleMenu scroll.lua staggers each row's OnCommand by 75 ms.
const ROW_STAGGER: f32 = 0.075;
const ROW_ENTRY_DURATION: f32 = 0.2;
const ROW_EXIT_DURATION: f32 = 0.18;
// GainFocusCommand queues a glow-in, then changes color during the glow-out.
const FOCUS_GLOW_IN: f32 = 0.1;
const FOCUS_GLOW_OUT: f32 = 0.05;
const FOCUS_GLOW_ALPHA: f32 = 0.5;
const ATTRACT_TIMEOUT: f32 = 30.0;
const HAT_DROP_DURATION: f32 = 1.333;
const MENU_TEXT_SHADOW: f32 = 0.5;
const SRPG10_TEXT_SHADOW: f32 = 0.4;

const NORMAL_COLOR_HEX: &str = "#888888";

pub const OPTION_COUNT: usize = 4;
const MAX_OPTION_COUNT: usize = OPTION_COUNT + 1;

#[inline]
const fn option_count(state: &State) -> usize {
    menu_items(state).len()
}

#[inline]
const fn menu_items(state: &State) -> &'static [MainMenuItem] {
    main_menu_items(
        matches!(state.runtime_view.coin_mode, deadsync_config::coin::CoinMode::Home),
        state.runtime_view.allow_shutdown_host,
    )
}

const MENU_BELOW_LOGO: f32 = 29.0;
const MENU_ROW_SPACING: f32 = 28.0;
const MENU_EDGE_MARGIN: f32 = 14.0;
const MENU_FOOTER_RESERVE: f32 = 32.0 + MENU_EDGE_MARGIN;
const MENU_FOCUS_ZOOM: f32 = 0.5;
const MENU_UNFOCUSED_ZOOM: f32 = 0.4;

fn menu_row_layout(rows: usize, logo_bottom: f32) -> (f32, f32) {
    // The optional Shutdown row needs the full band between logo and footer
    // to keep a 20px pitch with Unprofessional at its native title zoom.
    let margin = if rows > OPTION_COUNT {
        MENU_EDGE_MARGIN
    } else {
        MENU_BELOW_LOGO
    };
    let base_y = logo_bottom + margin;
    let available = (screen_height() - MENU_FOOTER_RESERVE - base_y).max(0.0);
    let gaps = rows.saturating_sub(1).max(1) as f32;
    (base_y, (available / gaps).min(MENU_ROW_SPACING))
}

const INFO_PX: f32 = 15.0;
const INFO_GAP: f32 = 5.0;
const INFO_MARGIN_ABOVE: f32 = 20.0;
const STATUS_BASE_X: f32 = 10.0;
const STATUS_BASE_Y: f32 = 15.0;
const STATUS_ZOOM: f32 = 0.8;
const STATUS_LINE_HEIGHT: f32 = 18.0;
const STATUS_BLOCK_GAP: f32 = 6.0;

#[derive(Clone)]
struct StatusTextCache<K, const N: usize> {
    key: K,
    main: Arc<str>,
    lines: [Option<Arc<str>>; N],
    line_count: usize,
}

fn groove_error_text(kind: MainMenuGrooveError) -> Option<Arc<str>> {
    Some(match kind {
        MainMenuGrooveError::Disabled => return None,
        MainMenuGrooveError::MachineOffline => tr("Menu", "MachineOffline"),
        MainMenuGrooveError::CannotConnect => tr("Menu", "CannotConnect"),
        MainMenuGrooveError::TimedOut => tr("Menu", "TimedOut"),
        MainMenuGrooveError::InvalidResponse => tr("Menu", "FailedToLoad"),
    })
}

fn arrowcloud_error_text(kind: MainMenuArrowCloudError) -> Option<Arc<str>> {
    Some(match kind {
        MainMenuArrowCloudError::Disabled => return None,
        MainMenuArrowCloudError::TimedOut => tr("Menu", "TimedOut"),
        MainMenuArrowCloudError::HostBlocked => tr("Menu", "HostBlocked"),
        MainMenuArrowCloudError::CannotConnect => tr("Menu", "CannotConnect"),
    })
}

#[derive(Clone, PartialEq, Eq)]
struct InfoTextKey {
    banner_tag: Option<String>,
    song_count: usize,
    pack_count: usize,
    course_count: usize,
}

/// Locale-owned chrome compiled once and replaced only when translations change.
struct MenuChromeText {
    i18n_revision: u64,
    options: [Arc<str>; OPTION_COUNT + 1],
    event_mode: Arc<str>,
    press_start: Arc<str>,
    smx_warnings: [Arc<str>; 2],
}

#[derive(Clone, Copy)]
enum FocusTween {
    Idle,
    Gain {
        elapsed: f32,
        focus_from: f32,
        glow_from: f32,
    },
    Lose {
        elapsed: f32,
        focus_from: f32,
        glow_from: f32,
    },
}

#[derive(Clone, Copy)]
struct RowAnim {
    focus: f32,
    glow_alpha: f32,
    tween: FocusTween,
}

const ROW_FOCUSED: RowAnim = RowAnim {
    focus: 1.0,
    glow_alpha: 0.0,
    tween: FocusTween::Idle,
};
const ROW_UNFOCUSED: RowAnim = RowAnim {
    focus: 0.0,
    glow_alpha: 0.0,
    tween: FocusTween::Idle,
};

fn build_chrome_text(i18n_revision: u64) -> MenuChromeText {
    MenuChromeText {
        i18n_revision,
        options: [
            tr("Menu", "Gameplay"),
            tr("Menu", "Options"),
            tr("Menu", "FindContent"),
            tr("Menu", "Exit"),
            tr("Menu", "Shutdown"),
        ],
        event_mode: tr("Common", "EventMode"),
        press_start: tr("Common", "PressStart"),
        smx_warnings: [
            tr("Menu", "SmxAssignWarning1"),
            tr("Menu", "SmxAssignWarning2"),
        ],
    }
}

pub struct State {
    pub selected_index: usize,
    pub active_color_index: i32,
    pub rainbow_mode: bool,
    pub started_by_p2: bool,
    runtime_view: MainMenuRuntimeView,
    bg: visual_style_bg::State,
    chrome_text: RefCell<MenuChromeText>,
    info_text_cache: RefCell<Option<(InfoTextKey, Arc<str>)>>,
    local_ip_text_cache: RefCell<Option<(Arc<str>, Arc<str>)>>,
    groovestats_text_cache: RefCell<Option<StatusTextCache<MainMenuGrooveStatus, 3>>>,
    arrowcloud_text_cache: RefCell<Option<StatusTextCache<MainMenuArrowCloudStatus, 1>>>,
    credit_text_cache: RefCell<Option<(u32, Arc<str>)>>,
    menu_lr_chord: screen_input::MenuLrChordTracker,
    menu_lr_undo: [i8; 2],
    row_anims: [RowAnim; MAX_OPTION_COUNT],
    idle_elapsed: f32,
    hat_drop_elapsed: f32,
}

impl ThemeMainMenu for crate::SimplyLoveTheme {
    type MenuState = State;
    type MenuRuntimeView = MainMenuRuntimeView;
    type MenuInput = InputEvent;
    type MenuRawKey = RawKeyboardEvent;
    type MenuVisualPolicy = crate::views::SimplyLoveVisualPolicyView;

    fn init_menu(color_index: i32) -> State {
        let mut state = init();
        state.active_color_index = color_index;
        state
    }

    fn menu_color_index(state: &State) -> i32 {
        state.active_color_index
    }

    fn set_menu_color_index(state: &mut State, color_index: i32) {
        state.active_color_index = color_index;
    }

    fn sync_menu_runtime(state: &mut State, view: MainMenuRuntimeView) {
        sync_runtime_view(state, view);
    }

    fn update_menu<R>(state: &mut State, delta_time: f32, phase: MainMenuPhase) -> ThemeEffect<R> {
        match phase {
            MainMenuPhase::Active => update(state, delta_time),
            MainMenuPhase::Entering => update_attract(state, delta_time),
        }
    }

    fn handle_menu_input<R>(state: &mut State, input: &InputEvent) -> ThemeEffect<R> {
        handle_input(state, input)
    }

    fn handle_menu_raw_key<R>(
        state: &mut State,
        key: &RawKeyboardEvent,
    ) -> ThemeInputResult<Self::Screen, R> {
        match handle_raw_key_event(state, key) {
            ThemeEffect::None => ThemeInputResult::ignored(),
            effect => ThemeInputResult::consumed(effect),
        }
    }

    fn push_menu_actors(
        actors: &mut Vec<Actor>,
        state: &State,
        frame: MainMenuFrame<'_, Self::Screen, Self::MenuVisualPolicy>,
    ) {
        let fade = super::transitions::screen_fade_view(Screen::Menu, frame.transition);
        push_actors(
            actors,
            state,
            frame.update_banner_tag,
            frame.alpha_multiplier,
            fade.menu_entry_elapsed,
            fade.menu_exit_elapsed,
            frame.visual_policy,
        );
    }

    fn push_menu_exit_overlay(
        actors: &mut Vec<Actor>,
        state: &State,
        transition: &TransitionState<Self::Screen>,
        visual_policy: Self::MenuVisualPolicy,
    ) {
        let fade = super::transitions::screen_fade_view(Screen::Menu, transition);
        if let Some(elapsed) = fade.menu_exit_elapsed {
            actors.extend(crate::screens::components::menu::menu_splash::build(
                state.active_color_index,
                &visual_policy.assets.effects,
                elapsed,
            ));
        }
    }
}

#[must_use]
pub fn init() -> State {
    let i18n_revision = i18n::revision();
    State {
        selected_index: 0,
        active_color_index: color::DEFAULT_COLOR_INDEX, // was 0
        rainbow_mode: false,
        started_by_p2: false,
        runtime_view: MainMenuRuntimeView::default(),
        bg: visual_style_bg::State::new(),
        chrome_text: RefCell::new(build_chrome_text(i18n_revision)),
        info_text_cache: RefCell::new(None),
        local_ip_text_cache: RefCell::new(None),
        groovestats_text_cache: RefCell::new(None),
        arrowcloud_text_cache: RefCell::new(None),
        credit_text_cache: RefCell::new(None),
        menu_lr_chord: screen_input::MenuLrChordTracker::default(),
        menu_lr_undo: [0; 2],
        row_anims: [
            ROW_FOCUSED,
            ROW_UNFOCUSED,
            ROW_UNFOCUSED,
            ROW_UNFOCUSED,
            ROW_UNFOCUSED,
        ],
        idle_elapsed: 0.0,
        hat_drop_elapsed: 0.0,
    }
}

pub fn reset_for_entry(state: &mut State) {
    let active_color_index = state.active_color_index;
    *state = init();
    state.active_color_index = active_color_index;
}

pub fn sync_runtime_view(state: &mut State, view: MainMenuRuntimeView) {
    if state.runtime_view.credits != view.credits {
        state.credit_text_cache.get_mut().take();
    }
    if state.runtime_view.installed_version != view.installed_version {
        state.info_text_cache.get_mut().take();
    }
    state.runtime_view = view;
    let selected_index = state
        .selected_index
        .min(option_count(state).saturating_sub(1));
    set_selected(state, selected_index);
}

fn credit_text(state: &State) -> Arc<str> {
    if let Some((credits, text)) = state.credit_text_cache.borrow().as_ref()
        && *credits == state.runtime_view.credits
    {
        return Arc::clone(text);
    }
    let text: Arc<str> = Arc::from(crate::i18n::tr_fmt("UiMessages", "CREDITS", &[("arg0", &(state.runtime_view.credits).to_string())]).to_string());
    *state.credit_text_cache.borrow_mut() = Some((state.runtime_view.credits, Arc::clone(&text)));
    text
}

#[inline(always)]
fn accelerate(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t
}

#[inline(always)]
fn decelerate(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    (1.0 - t).mul_add(-(1.0 - t), 1.0)
}

#[inline(always)]
fn mix(from: f32, to: f32, amount: f32) -> f32 {
    (to - from).mul_add(amount, from)
}

fn update_gain(row: &mut RowAnim, elapsed: f32, focus_from: f32, glow_from: f32) {
    if elapsed < FOCUS_GLOW_IN {
        row.focus = focus_from;
        row.glow_alpha = mix(
            glow_from,
            FOCUS_GLOW_ALPHA,
            accelerate(elapsed / FOCUS_GLOW_IN),
        );
        row.tween = FocusTween::Gain {
            elapsed,
            focus_from,
            glow_from,
        };
        return;
    }

    let progress = decelerate((elapsed - FOCUS_GLOW_IN) / FOCUS_GLOW_OUT);
    row.focus = mix(focus_from, 1.0, progress);
    row.glow_alpha = mix(FOCUS_GLOW_ALPHA, 0.0, progress);
    row.tween = if elapsed < FOCUS_GLOW_IN + FOCUS_GLOW_OUT {
        FocusTween::Gain {
            elapsed,
            focus_from,
            glow_from,
        }
    } else {
        FocusTween::Idle
    };
}

fn update_lose(row: &mut RowAnim, elapsed: f32, focus_from: f32, glow_from: f32) {
    let progress = accelerate(elapsed / FOCUS_GLOW_IN);
    row.focus = mix(focus_from, 0.0, progress);
    row.glow_alpha = mix(glow_from, 0.0, progress);
    row.tween = if elapsed < FOCUS_GLOW_IN {
        FocusTween::Lose {
            elapsed,
            focus_from,
            glow_from,
        }
    } else {
        FocusTween::Idle
    };
}

fn update_row_anim(row: &mut RowAnim, dt: f32) {
    match row.tween {
        FocusTween::Idle => {}
        FocusTween::Gain {
            elapsed,
            focus_from,
            glow_from,
        } => update_gain(row, elapsed + dt, focus_from, glow_from),
        FocusTween::Lose {
            elapsed,
            focus_from,
            glow_from,
        } => update_lose(row, elapsed + dt, focus_from, glow_from),
    }
}

pub fn update<R>(state: &mut State, dt: f32) -> ThemeEffect<R> {
    if !dt.is_finite() || dt <= 0.0 {
        return ThemeEffect::None;
    }
    for row in &mut state.row_anims {
        update_row_anim(row, dt);
    }
    update_attract(state, dt)
}

pub fn update_attract<R>(state: &mut State, dt: f32) -> ThemeEffect<R> {
    if !dt.is_finite() || dt <= 0.0 {
        return ThemeEffect::None;
    }
    state.hat_drop_elapsed = (state.hat_drop_elapsed + dt).min(HAT_DROP_DURATION);
    if state.idle_elapsed >= ATTRACT_TIMEOUT {
        return ThemeEffect::None;
    }
    state.idle_elapsed = (state.idle_elapsed + dt).min(ATTRACT_TIMEOUT);
    if state.idle_elapsed >= ATTRACT_TIMEOUT {
        ThemeEffect::Navigate(Screen::Init)
    } else {
        ThemeEffect::None
    }
}

#[inline(always)]
const fn reset_idle(state: &mut State) {
    state.idle_elapsed = 0.0;
}

// Keyboard input is handled centrally via the virtual dispatcher in app
// Screen-specific raw keyboard handling for Menu (e.g., F4 to Sandbox)
pub const fn handle_raw_key_event<R>(state: &mut State, key: &RawKeyboardEvent) -> ThemeEffect<R> {
    reset_idle(state);
    if !key.pressed {
        return ThemeEffect::None;
    }
    match key.code {
        KeyCode::F4 => return ThemeEffect::Navigate(Screen::Sandbox),
        KeyCode::Escape => return ThemeEffect::Navigate(Screen::Init),
        _ => {}
    }
    ThemeEffect::None
}

#[must_use]
pub fn in_transition() -> (Vec<Actor>, f32) {
    transitions::fade_in_black(TRANSITION_IN_DURATION, 1100)
}

#[must_use]
pub const fn out_transition() -> (Vec<Actor>, f32) {
    // Simply Love's ScreenTitleMenu out actor only holds the screen for one
    // second. The menu owns its actor fades and the shell adds the fly burst.
    (Vec::new(), TRANSITION_OUT_DURATION)
}

#[must_use]
pub fn cancel_transition() -> (Vec<Actor>, f32) {
    let actor = act!(quad:
        align(0.0, 0.0): xy(0.0, 0.0):
        zoomto(screen_width(), screen_height()):
        diffuse(1.0, 1.0, 1.0, 0.0):
        z(1200):
        decelerate(TRANSITION_OUT_DURATION): alpha(1.0)
    );
    (vec![actor], TRANSITION_OUT_DURATION)
}

fn smooth_p(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.5 {
        2.0 * t * t
    } else {
        (2.0 * (1.0 - t)).mul_add(-(1.0 - t), 1.0)
    }
}

fn brand_exit_alpha(elapsed: Option<f32>) -> f32 {
    elapsed.map_or(1.0, |t| 1.0 - smooth_p(t / BRAND_EXIT_DURATION))
}

fn logo_shadow_exit_scale(elapsed: Option<f32>) -> f32 {
    elapsed.map_or(1.0, |t| {
        1.0 - (t / LOGO_SHADOW_EXIT_DURATION).clamp(0.0, 1.0)
    })
}

fn secondary_entry_alpha(elapsed: Option<f32>) -> f32 {
    elapsed.map_or(1.0, |t| {
        ((t - SECONDARY_ENTRY_DELAY) / SECONDARY_ENTRY_DURATION).clamp(0.0, 1.0)
    })
}

fn row_exit_alpha(index: usize, elapsed: Option<f32>) -> f32 {
    elapsed.map_or(1.0, |t| {
        let fade_t = ROW_STAGGER.mul_add(-(index as f32), t) / ROW_EXIT_DURATION;
        1.0 - fade_t.clamp(0.0, 1.0)
    })
}

fn row_entry_alpha(index: usize, elapsed: Option<f32>) -> f32 {
    elapsed.map_or(1.0, |t| {
        (ROW_STAGGER.mul_add(-(index as f32), t) / ROW_ENTRY_DURATION).clamp(0.0, 1.0)
    })
}

#[inline(always)]
fn mix_rgba(from: [f32; 4], to: [f32; 4], amount: f32) -> [f32; 4] {
    [
        mix(from[0], to[0], amount),
        mix(from[1], to[1], amount),
        mix(from[2], to[2], amount),
        mix(from[3], to[3], amount),
    ]
}

pub fn clear_render_cache(state: &State) {
    *state.info_text_cache.borrow_mut() = None;
    *state.local_ip_text_cache.borrow_mut() = None;
    *state.groovestats_text_cache.borrow_mut() = None;
    *state.arrowcloud_text_cache.borrow_mut() = None;
}

fn sync_i18n_cache(state: &State) {
    let revision = i18n::revision();
    if state.chrome_text.borrow().i18n_revision == revision {
        return;
    }
    clear_render_cache(state);
    *state.chrome_text.borrow_mut() = build_chrome_text(revision);
}

#[inline(always)]
fn menu_info_text(state: &State, update_banner_tag: Option<&str>) -> Arc<str> {
    let (song_count, pack_count, course_count) = (
        state.runtime_view.song_count,
        state.runtime_view.pack_count,
        state.runtime_view.course_count,
    );
    // Compare against the cached key without copying the banner tag.
    if let Some((cached_key, text)) = state.info_text_cache.borrow().as_ref()
        && cached_key.banner_tag.as_deref() == update_banner_tag
        && cached_key.song_count == song_count
        && cached_key.pack_count == pack_count
        && cached_key.course_count == course_count
    {
        return text.clone();
    }
    let key = InfoTextKey {
        banner_tag: update_banner_tag.map(str::to_owned),
        song_count,
        pack_count,
        course_count,
    };

    let mut version_line = tr_fmt(
        "Menu",
        "VersionLine",
        &[("version", &state.runtime_view.installed_version)],
    )
    .to_string();
    if let Some(tag) = key.banner_tag.as_deref() {
        let suffix = tr_fmt("Menu", "UpdateAvailableSuffix", &[("version", tag)]);
        version_line.push(' ');
        version_line.push_str(&suffix);
    }
    let songs = key.song_count.to_string();
    let packs = key.pack_count.to_string();
    let courses = key.course_count.to_string();
    let summary = tr_fmt(
        "Menu",
        "SongSummary",
        &[("songs", &songs), ("packs", &packs), ("courses", &courses)],
    );
    let text = Arc::<str>::from(format!("{version_line}\n{summary}"));
    *state.info_text_cache.borrow_mut() = Some((key, text.clone()));
    text
}

#[inline(always)]
fn groove_service_name(boogie: bool) -> Arc<str> {
    if boogie {
        tr("Menu", "BoogieStatsName")
    } else {
        tr("Menu", "GrooveStatsName")
    }
}

fn build_groovestats_text(
    key: MainMenuGrooveStatus,
) -> Option<StatusTextCache<MainMenuGrooveStatus, 3>> {
    let mut lines = [None, None, None];
    let (main, line_count) = match key {
        MainMenuGrooveStatus::Pending { boogie } => {
            let service = groove_service_name(boogie);
            (
                tr_fmt("Menu", "ServicePending", &[("service", service.as_ref())]),
                0,
            )
        }
        MainMenuGrooveStatus::Error { boogie, kind } => {
            lines[0] = Some(groove_error_text(kind)?);
            let service = groove_service_name(boogie);
            (
                tr_fmt(
                    "Menu",
                    "ServiceNotConnected",
                    &[("service", service.as_ref())],
                ),
                1,
            )
        }
        MainMenuGrooveStatus::Connected {
            boogie,
            get_scores,
            leaderboard,
            auto_submit,
        } => {
            let disabled_mask = u8::from(!get_scores)
                | (u8::from(!leaderboard) << 1)
                | (u8::from(!auto_submit) << 2);
            if disabled_mask == 0 {
                let service = groove_service_name(boogie);
                (
                    tr_fmt("Menu", "ServiceConnected", &[("service", service.as_ref())]),
                    0,
                )
            } else if disabled_mask == 0b111 {
                (tr("Menu", "GrooveStatsDisabled"), 0)
            } else {
                let mut line_count = 0;
                if disabled_mask & 0b001 != 0 {
                    lines[line_count] = Some(tr("Menu", "GetScoresDisabled"));
                    line_count += 1;
                }
                if disabled_mask & 0b010 != 0 {
                    lines[line_count] = Some(tr("Menu", "LeaderboardDisabled"));
                    line_count += 1;
                }
                if disabled_mask & 0b100 != 0 {
                    lines[line_count] = Some(tr("Menu", "AutoSubmitDisabled"));
                    line_count += 1;
                }
                (tr("Menu", "GrooveStatsWarn"), line_count)
            }
        }
    };
    Some(StatusTextCache {
        key,
        main,
        lines,
        line_count,
    })
}

fn groovestats_text(state: &State) -> Option<StatusTextCache<MainMenuGrooveStatus, 3>> {
    let key = state.runtime_view.groovestats;
    if let Some(cache) = state.groovestats_text_cache.borrow().as_ref()
        && cache.key == key
    {
        return Some(cache.clone());
    }
    let cache = build_groovestats_text(key)?;
    *state.groovestats_text_cache.borrow_mut() = Some(cache.clone());
    Some(cache)
}

fn build_arrowcloud_text(
    key: MainMenuArrowCloudStatus,
) -> Option<StatusTextCache<MainMenuArrowCloudStatus, 1>> {
    let mut lines = [None];
    let (main, line_count) = match key {
        MainMenuArrowCloudStatus::Pending => (tr("Menu", "ArrowCloudPending"), 0),
        MainMenuArrowCloudStatus::Connected => (tr("Menu", "ArrowCloudConnected"), 0),
        MainMenuArrowCloudStatus::Error(kind) => {
            lines[0] = Some(arrowcloud_error_text(kind)?);
            (tr("Menu", "ArrowCloudDisabled"), 1)
        }
    };
    Some(StatusTextCache {
        key,
        main,
        lines,
        line_count,
    })
}

fn arrowcloud_text(state: &State) -> Option<StatusTextCache<MainMenuArrowCloudStatus, 1>> {
    let key = state.runtime_view.arrowcloud;
    if let Some(cache) = state.arrowcloud_text_cache.borrow().as_ref()
        && cache.key == key
    {
        return Some(cache.clone());
    }
    let cache = build_arrowcloud_text(key)?;
    *state.arrowcloud_text_cache.borrow_mut() = Some(cache.clone());
    Some(cache)
}

fn local_ip_text(state: &State) -> Option<Arc<str>> {
    let ip = state.runtime_view.local_ip.as_ref()?;
    if let Some((cached_ip, text)) = state.local_ip_text_cache.borrow().as_ref()
        && cached_ip == ip
    {
        return Some(text.clone());
    }
    let text = tr_fmt("Menu", "LocalIpAddress", &[("address", ip.as_ref())]);
    *state.local_ip_text_cache.borrow_mut() = Some((ip.clone(), text.clone()));
    Some(text)
}

#[inline(always)]
fn status_text_actor(
    text: Arc<str>,
    align_x: f32,
    x: f32,
    y: f32,
    zoom: f32,
    alpha: f32,
    shadow: f32,
    align_text: TextAlign,
) -> Actor {
    let mut actor = act!(text:
        font("miso"):
        settext(text):
        align(align_x, 0.0):
        xy(x, y):
        zoom(zoom):
        shadowlength(shadow):
        z(200)
    );
    if let Actor::Text {
        color,
        align_text: text_align,
        ..
    } = &mut actor
    {
        color[3] = alpha;
        *text_align = align_text;
    }
    actor
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    update_banner_tag: Option<&str>,
    alpha_multiplier: f32,
    entry_elapsed: Option<f32>,
    exit_elapsed: Option<f32>,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    sync_i18n_cache(state);
    let chrome_text = state.chrome_text.borrow();
    let mut lp = LogoParams::default();
    if visual_policy.title_logo_texture_key == Some(crate::visual_styles::ECS15_TITLE_LOGO) {
        // Match the source logo's 0.4 doubleres zoom without overflowing 4:3.
        let logo_w = (3141.0_f32 * 0.2).min(screen_width() - 24.0);
        lp.target_h = logo_w * 953.0 / 3141.0;
        lp.top_margin += LogoParams::default().target_h - lp.target_h;
    }
    actors.reserve(96);

    // 1) background component (never fades)
    let backdrop = if state.rainbow_mode {
        [1.0, 1.0, 1.0, 1.0]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    };
    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: backdrop,
            alpha_mul: 1.0,
            visual_policy,
        },
    );

    // If fully faded, don't create the other actors
    if alpha_multiplier <= 0.0 {
        return;
    }

    // --- The rest of the function is the same, but uses the passed-in alpha_multiplier ---

    // 2) logo + info
    let info2_y_tl = lp.top_margin - INFO_MARGIN_ABOVE - INFO_PX;
    let info1_y_tl = info2_y_tl - INFO_PX - INFO_GAP;

    let brand_alpha = alpha_multiplier * brand_exit_alpha(exit_elapsed);
    let logo_shadow_scale = logo_shadow_exit_scale(exit_elapsed);
    let secondary_alpha = secondary_entry_alpha(entry_elapsed);
    let secondary_shadow = if visual_policy.srpg10_tint {
        SRPG10_TEXT_SHADOW
    } else {
        0.0
    };
    let logo_actors = logo::build_logo(
        lp,
        visual_policy.title_logo_texture_key,
        state.runtime_view.game,
    );
    for mut actor in logo_actors {
        if let Actor::Sprite {
            tint, shadow_len, ..
        } = &mut actor
        {
            tint[3] *= brand_alpha;
            shadow_len[0] *= logo_shadow_scale;
            shadow_len[1] *= logo_shadow_scale;
        }
        actors.push(actor);
    }

    if visual_policy.holiday_cheer {
        // The reference drops the hat to eight pixels above the logo's top.
        // Keep that offset on DeadSync's own logo and event-logo layouts.
        let progress = decelerate((state.hat_drop_elapsed / HAT_DROP_DURATION).clamp(0.0, 1.0));
        let y = mix(screen_center_y() - 636.0 / 2.0, lp.top_margin - 8.0, progress);
        actors.push(act!(sprite_static(crate::holiday::HAT_TEXTURE):
            align(0.5, 0.5): xy(screen_center_x() + 130.0, y):
            setsize(748.0 * 0.225, 636.0 * 0.225): rotationz(-15.0):
            diffuse(1.0, 1.0, 1.0, brand_alpha)
        ));
    }

    let mut info_color = [1.0, 1.0, 1.0, 1.0];
    info_color[3] *= brand_alpha * secondary_alpha;

    actors.push(act!(text:
        align(0.5, 0.0): xy(screen_center_x(), info1_y_tl): zoom(0.8):
        font("miso"): settext(menu_info_text(state, update_banner_tag)): horizalign(center):
        shadowlength(secondary_shadow):
        diffuse(info_color[0], info_color[1], info_color[2], info_color[3])
    ));

    // 3) menu list
    let (base_y, row_spacing) = menu_row_layout(option_count(state), lp.top_margin + lp.target_h);
    let (selected, normal) = if visual_policy.srpg10_tint {
        (
            color::srpg10_rgba(state.active_color_index),
            [1.0, 1.0, 1.0, 1.0],
        )
    } else {
        (
            color::menu_selected_rgba(state.active_color_index),
            deadlib_present::color::rgba_hex(NORMAL_COLOR_HEX),
        )
    };

    let menu_font = machine_font_key(visual_policy.machine_font, FontRole::Bold);
    let menu_center_x = screen_center_x();
    for (index, label) in chrome_text.options[..option_count(state)]
        .iter()
        .enumerate()
    {
        let is_selected = index == state.selected_index;
        let zoom = if is_selected {
            MENU_FOCUS_ZOOM
        } else {
            MENU_UNFOCUSED_ZOOM
        };
        let row_anim = state.row_anims[index];
        let mut row_color = mix_rgba(normal, selected, row_anim.focus);
        let row_alpha = alpha_multiplier
            * row_entry_alpha(index, entry_elapsed)
            * row_exit_alpha(index, exit_elapsed);
        row_color[3] *= row_alpha;
        let glow_alpha = row_anim.glow_alpha * row_alpha;
        let center_y = (index as f32).mul_add(row_spacing, base_y);
        // Arrow Cloud's ScreenTitleMenu scroll.lua zooms the bitmap directly.
        // Unprofessional's 100px line box includes substantial blank space.
        actors.push(act!(text:
            align(0.5, 0.5):
            xy(menu_center_x, center_y):
            zoom(zoom):
            diffuse(row_color[0], row_color[1], row_color[2], row_color[3]):
            glow(1.0, 1.0, 1.0, glow_alpha):
            shadowlength(MENU_TEXT_SHADOW):
            font(menu_font):
            settext(Arc::clone(label)):
            horizalign(center)
        ));
    }

    // --- footer bar ---
    let mut footer_fg = [1.0, 1.0, 1.0, 1.0];
    footer_fg[3] *= alpha_multiplier;
    let credit_text = credit_text(state);
    let footer_title = match state.runtime_view.coin_mode {
        deadsync_config::coin::CoinMode::Home => chrome_text.event_mode.as_ref(),
        deadsync_config::coin::CoinMode::Free if state.runtime_view.event_mode => {
            chrome_text.event_mode.as_ref()
        }
        deadsync_config::coin::CoinMode::Free => "FREE PLAY",
        deadsync_config::coin::CoinMode::Pay => credit_text.as_ref(),
    };
    let footer_prompt = if state.runtime_view.can_start {
        chrome_text.press_start.as_ref()
    } else {
        "INSERT COIN"
    };
    actors.push(screen_bar::build_title_menu(screen_bar::ScreenBarParams {
        visual_policy,
        title: footer_title,
        title_placement: screen_bar::ScreenBarTitlePlacement::Center,
        position: screen_bar::ScreenBarPosition::Bottom,
        transparent: true,
        left_text: Some(footer_prompt),
        center_text: None,
        right_text: Some(footer_prompt),
        left_avatar: None,
        right_avatar: None,
        fg_color: footer_fg,
    }));

    let status_alpha = alpha_multiplier * secondary_alpha;
    let mut status_next_y = STATUS_BASE_Y;

    // --- Local IP (optional, top-left) ---
    if let Some(text) = local_ip_text(state) {
        actors.push(status_text_actor(
            text,
            0.0,
            STATUS_BASE_X,
            status_next_y,
            STATUS_ZOOM,
            status_alpha,
            secondary_shadow,
            TextAlign::Left,
        ));
        status_next_y += STATUS_LINE_HEIGHT.mul_add(STATUS_ZOOM, STATUS_BLOCK_GAP);
    }

    // --- GrooveStats Info Pane ---
    if let Some(gs_text) = groovestats_text(state) {
        actors.push(status_text_actor(
            gs_text.main.clone(),
            0.0,
            STATUS_BASE_X,
            status_next_y,
            STATUS_ZOOM,
            status_alpha,
            secondary_shadow,
            TextAlign::Left,
        ));
        for line_idx in 0..gs_text.line_count {
            if let Some(text) = gs_text.lines[line_idx].as_ref() {
                actors.push(status_text_actor(
                    text.clone(),
                    0.0,
                    STATUS_BASE_X,
                    (STATUS_LINE_HEIGHT * (line_idx as f32 + 1.0))
                        .mul_add(STATUS_ZOOM, status_next_y),
                    STATUS_ZOOM,
                    status_alpha,
                    secondary_shadow,
                    TextAlign::Left,
                ));
            }
        }
        status_next_y = (STATUS_LINE_HEIGHT * (gs_text.line_count as f32 + 1.0))
            .mul_add(STATUS_ZOOM, status_next_y + STATUS_BLOCK_GAP);
    }

    // --- ArrowCloud Info Pane ---
    if let Some(ac_text) = arrowcloud_text(state) {
        actors.push(status_text_actor(
            ac_text.main.clone(),
            0.0,
            STATUS_BASE_X,
            status_next_y,
            STATUS_ZOOM,
            status_alpha,
            secondary_shadow,
            TextAlign::Left,
        ));
        for line_idx in 0..ac_text.line_count {
            if let Some(text) = ac_text.lines[line_idx].as_ref() {
                actors.push(status_text_actor(
                    text.clone(),
                    0.0,
                    STATUS_BASE_X,
                    (STATUS_LINE_HEIGHT * (line_idx as f32 + 1.0))
                        .mul_add(STATUS_ZOOM, status_next_y),
                    STATUS_ZOOM,
                    status_alpha,
                    secondary_shadow,
                    TextAlign::Left,
                ));
            }
        }
        status_next_y = (STATUS_LINE_HEIGHT * (ac_text.line_count as f32 + 1.0))
            .mul_add(STATUS_ZOOM, status_next_y + STATUS_BLOCK_GAP);
    }

    // --- StepManiaX pad warning (only when two pads share a P1/P2 jumper and no
    // assignment resolves them, so the user knows to assign their pads). ---
    if let Some(conflict) = state.runtime_view.smx_conflict {
        // Two short lines (kept compact for the main screen).
        for (i, text) in chrome_text.smx_warnings.iter().enumerate() {
            let y = (STATUS_LINE_HEIGHT * i as f32).mul_add(STATUS_ZOOM, status_next_y);
            let mut actor = status_text_actor(
                Arc::clone(text),
                0.0,
                STATUS_BASE_X,
                y,
                STATUS_ZOOM,
                status_alpha,
                secondary_shadow,
                TextAlign::Left,
            );
            if let Actor::Text { color, .. } = &mut actor {
                // Amber warning (alpha already applied by status_text_actor).
                color[..3].copy_from_slice(&conflict.color_rgb);
            }
            actors.push(actor);
        }
    }
}

// Signature changed to accept the alpha_multiplier
pub fn get_actors(
    state: &State,
    update_banner_tag: Option<&str>,
    alpha_multiplier: f32,
) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(96);
    push_actors(
        &mut actors,
        state,
        update_banner_tag,
        alpha_multiplier,
        None,
        None,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    actors
}

#[inline(always)]
const fn move_selection(state: &mut State, delta: isize) {
    let n = option_count(state) as isize;
    let cur = state.selected_index as isize;
    set_selected(state, (cur + delta).rem_euclid(n) as usize);
}

const fn set_selected(state: &mut State, selected_index: usize) {
    let old_index = state.selected_index;
    if old_index == selected_index {
        return;
    }

    let old = state.row_anims[old_index];
    state.row_anims[old_index].tween = FocusTween::Lose {
        elapsed: 0.0,
        focus_from: old.focus,
        glow_from: old.glow_alpha,
    };
    let new = state.row_anims[selected_index];
    state.row_anims[selected_index].tween = FocusTween::Gain {
        elapsed: 0.0,
        focus_from: new.focus,
        glow_from: new.glow_alpha,
    };
    state.selected_index = selected_index;
}

#[inline(always)]
fn start_selected<R>(state: &mut State, started_by_p2: bool) -> ThemeEffect<R> {
    state.started_by_p2 = started_by_p2;
    let effect = match menu_items(state).get(state.selected_index) {
        Some(MainMenuItem::Play) => ThemeEffect::Navigate(Screen::SelectProfile),
        Some(MainMenuItem::Options) => ThemeEffect::Navigate(Screen::Options),
        Some(MainMenuItem::Content) => ThemeEffect::Navigate(Screen::ContentBrowser),
        Some(MainMenuItem::Exit) => ThemeEffect::Exit,
        Some(MainMenuItem::Shutdown) => ThemeEffect::Shutdown,
        None => ThemeEffect::None,
    };
    ThemeEffect::sequence(ThemeEffect::UiCue(UiCue::Confirm), effect)
}

#[inline(always)]
const fn menu_nav_delta(action: VirtualAction) -> Option<isize> {
    match action {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up => Some(-1),
        VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down => Some(1),
        _ => None,
    }
}

// Event-driven virtual input handler
pub fn handle_input<R>(state: &mut State, ev: &InputEvent) -> ThemeEffect<R> {
    reset_idle(state);
    if let Some(side) = screen_input::menu_lr_side(ev.action)
        && !ev.pressed
    {
        state.menu_lr_undo[deadsync_profile::player_side_index(side)] = 0;
    }
    if let Some((side, nav)) = screen_input::three_key_menu_action(
        &mut state.menu_lr_chord,
        ev,
        state.runtime_view.dedicated_three_key_nav,
    ) {
        let side_ix = deadsync_profile::player_side_index(side);
        return match nav {
            screen_input::ThreeKeyMenuAction::Prev => {
                move_selection(state, -1);
                state.menu_lr_undo[side_ix] = 1;
                ThemeEffect::UiCue(UiCue::Change)
            }
            screen_input::ThreeKeyMenuAction::Next => {
                move_selection(state, 1);
                state.menu_lr_undo[side_ix] = -1;
                ThemeEffect::UiCue(UiCue::Change)
            }
            screen_input::ThreeKeyMenuAction::Confirm => {
                state.menu_lr_undo[side_ix] = 0;
                start_selected(state, side_ix == 1)
            }
            screen_input::ThreeKeyMenuAction::Cancel => {
                let undo = state.menu_lr_undo[side_ix];
                if undo != 0 {
                    move_selection(state, undo as isize);
                    state.menu_lr_undo[side_ix] = 0;
                    ThemeEffect::sequence(
                        ThemeEffect::UiCue(UiCue::Change),
                        ThemeEffect::Navigate(Screen::Init),
                    )
                } else {
                    ThemeEffect::Navigate(Screen::Init)
                }
            }
        };
    }
    if !ev.pressed {
        return ThemeEffect::None;
    }
    if let Some(delta) = menu_nav_delta(ev.action) {
        move_selection(state, delta);
        return ThemeEffect::UiCue(UiCue::Change);
    }
    match ev.action {
        VirtualAction::p1_start | VirtualAction::p2_start => {
            start_selected(state, matches!(ev.action, VirtualAction::p2_start))
        }
        VirtualAction::p1_back | VirtualAction::p2_back => ThemeEffect::Navigate(Screen::Init),
        _ => ThemeEffect::None,
    }
}

#[cfg(test)]
#[path = "menu_tests.rs"]
mod tests;
