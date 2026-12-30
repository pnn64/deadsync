use super::transitions;
use crate::SimplyLoveEffect as ThemeEffect;
use crate::act;
use crate::i18n::{tr, tr_fmt};
use crate::screens::Screen;
use crate::screens::components::shared::screen_bar::{
    ScreenBarParams, ScreenBarPosition, ScreenBarTitlePlacement,
};
use crate::screens::components::shared::{screen_bar, visual_style_bg};
use crate::screens::input as screen_input;
use crate::views::ProfilePickerView;
#[cfg(test)]
use deadlib_assets::AssetManager;
use deadlib_assets::AssetView;
use deadsync_assets::noteskin::{self, Noteskin};

use crate::color;
use deadlib_present::actors::{self, Actor};
use deadlib_present::space::{screen_center_x, screen_center_y};
use deadlib_render_core::BlendMode;
use deadsync_config::theme::GameFlag;
use deadsync_input::{InputEvent, VirtualAction};
use deadsync_notefield::{
    ModelMeshCache, noteskin_model_actor_from_draw, noteskin_model_actor_from_draw_cached,
};
use deadsync_noteskin::{NUM_QUANTIZATIONS, Quantization, Style};
use deadsync_profile as profile_data;
use deadsync_profile::picker::{PickerBack, PickerSeat, PickerSeats, PickerStart};
use deadsync_theme::profile_picker::{
    PROFILE_PICKER_VISIBLE_ROWS, ProfilePickerPanel, ProfilePickerScreenView,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/* ---------------------------- transitions ---------------------------- */
const TRANSITION_IN_DURATION: f32 = 0.4;
const TRANSITION_OUT_DURATION: f32 = 0.4;
// Simply Love:
// - PlayerFrame.lua: bouncebegin(0.35):zoom(0)
// - default.lua: OffCommand sleep(0.5) to let PlayerFrames tween out
const EXIT_ANIM_DURATION: f32 = 0.5;
const PLAYERFRAME_EXIT_ZOOM_OUT_DURATION: f32 = 0.35;

// Simply Love:
// PlayerFrame.lua: PlayerJoinedMessageCommand -> zoom(1.15):bounceend(0.175):zoom(1)
const JOIN_PULSE_ZOOM_IN: f32 = 1.15;
const JOIN_PULSE_DURATION: f32 = 0.175;

#[must_use]
pub const fn exit_anim_duration() -> f32 {
    EXIT_ANIM_DURATION
}

/* ------------------------------ layout ------------------------------- */
const ROW_H: f32 = 35.0;
const ROWS_VISIBLE: i32 = 9;
// Name scroller tween: offset (in rows) decays toward 0 with this exponential time
// constant so a navigation slides quickly but smoothly instead of snapping.
const SCROLL_TWEEN_TAU: f32 = 0.045;
// Snap the scroll offset to rest once it is within this many rows of settled.
const SCROLL_SNAP_EPS: f32 = 0.002;
const FRAME_BASE_W: f32 = 200.0;
const FRAME_W_SCROLLER: f32 = FRAME_BASE_W * 1.1;
const FRAME_W_JOIN: f32 = FRAME_BASE_W * 0.9;
const FRAME_H: f32 = 214.0;
const FRAME_BORDER: f32 = 2.0;
const FRAME_CX_OFF: f32 = 150.0;
const FRAME_IN_CROP_DUR: f32 = 0.30; // SL: smooth(0.3):cropbottom(0)
const OVERLAY_IN_DELAY: f32 = 0.30; // SL: sleep(0.3)
const OVERLAY_IN_DUR: f32 = 0.10; // SL: linear(0.1)

const INFO_W: f32 = FRAME_BASE_W * 0.475;
const INFO_X0_OFF: f32 = 15.5;
const INFO_PAD: f32 = 4.0;

const SCROLLER_W: f32 = FRAME_W_SCROLLER - INFO_W;
const SCROLLER_CX_OFF: f32 = -47.0;
const SCROLLER_TEXT_PAD_X: f32 = 6.0;

const AVATAR_BG_HEX: &str = "#283239aa";
const AVATAR_X_OFF: f32 = INFO_PAD * 1.125;
const AVATAR_Y_OFF: f32 = -103.5;
const AVATAR_HEART_X: f32 = 13.0;
const AVATAR_HEART_Y: f32 = 8.0;
const AVATAR_HEART_ZOOM: f32 = 0.09;
const AVATAR_TEXT_Y: f32 = 67.0;
const AVATAR_LABEL_ZOOM: f32 = 0.815; // SL: fallback avatar label zoom(0.815)

const INFO_LINE_Y_OFF: f32 = 18.0;
// Unified Y offset for side-by-side previews
const PREVIEW_Y_OFF: f32 = 42.0;

const TOTAL_SONGS_ZOOM: f32 = 0.65; // SL: TotalSongs zoom(0.65)
const MODS_ZOOM: f32 = 0.625; // SL: RecentMods zoom(0.625)
const MODS_Y_OFF: f32 = 47.0; // SL: RecentMods xy(...,47)

const SELECTED_NAME_Y_OFF: f32 = 160.0; // SL: SelectedProfileText y(160)
const SELECTED_NAME_ZOOM: f32 = 1.35; // SL: SelectedProfileText zoom(1.35)

const SHAKE_STEP_DUR: f32 = 0.1; // SL: bounceend(0.1) x3
const SHAKE_DUR: f32 = SHAKE_STEP_DUR * 3.0;

#[derive(Clone)]
struct Choice {
    kind: profile_data::ActiveProfile,
    display_name: Arc<str>,
    avatar_key: Option<Arc<str>>,
    total_songs: Arc<str>,
    recent_mods: Arc<str>,
    noteskin: profile_data::NoteSkin,
    judgment: profile_data::JudgmentGraphic,
    judgment_texture: Option<&'static str>,
}

pub struct State {
    pub active_color_index: i32,
    fast_switch: bool,
    seats: PickerSeats,
    p1_selected_index: usize,
    p2_selected_index: usize,
    exit_anim: bool,
    choices: Vec<Choice>,
    three_key_navigation: bool,
    bg: visual_style_bg::State,
    noteskin_cache: NoteskinCache,
    /// Picker-lifetime model geometry retained by stable noteskin slot ID.
    /// The cache grows only when a newly selected profile introduces a model,
    /// never evicts, and drops with the picker. Ordinary frames clone geometry
    /// handles while still evaluating the animated draw state every frame.
    model_mesh_cache: RefCell<ModelMeshCache>,
    /// Marker-expanded translations retained for this picker lifetime. Language
    /// changes rebuild screens, so render frames only clone these handles.
    join_text: Arc<str>,
    waiting_text: Arc<str>,
    p1_preview_noteskin: Option<Arc<Noteskin>>,
    p2_preview_noteskin: Option<Arc<Noteskin>>,
    preview_time: f32,
    preview_beat: f32,
    p1_join_pulse_t: f32,
    p2_join_pulse_t: f32,
    p1_shake_t: f32,
    p2_shake_t: f32,
    // Animated vertical offset (in rows) of the name scroller, lagging behind the
    // logical selected index and decaying to 0 to produce the scroll tween.
    p1_scroll_anim: f32,
    p2_scroll_anim: f32,
    menu_lr_chord: screen_input::MenuLrChordTracker,
    menu_lr_undo: [i8; 2],
}

/// Logic-thread-only cache owned for one profile-picker screen lifetime.
/// It is sized for the profile choices plus the default skin, warms the
/// default during screen init, and loads at most one skin on a menu-frame miss.
/// Entries are never evicted and are dropped with the screen; this cache is not
/// used during gameplay. There is no instrumentation because the bounded set is
/// visible in the picker, and its worst-case frame work is one noteskin load.
struct NoteskinCache {
    cache: HashMap<String, Arc<Noteskin>>,
    style: Style,
}

impl NoteskinCache {
    fn new(game: GameFlag, choice_count: usize) -> Self {
        let style = Style {
            num_cols: match game {
                GameFlag::Dance => 4,
                GameFlag::Pump => 5,
            },
            num_players: 1,
        };
        let mut cache = HashMap::with_capacity(choice_count.saturating_add(1));
        if let Ok(default_skin) =
            noteskin::load_itg_skin_cached(&style, profile_data::NoteSkin::DEFAULT_NAME)
        {
            cache.insert(
                profile_data::NoteSkin::DEFAULT_NAME.to_string(),
                default_skin,
            );
        }
        Self { cache, style }
    }

    fn get(&mut self, kind: &profile_data::NoteSkin) -> Option<Arc<Noteskin>> {
        let requested = kind.as_str();
        if let Some(cached) = self.cache.get(requested) {
            return Some(cached.clone());
        }

        if let Ok(loaded) = noteskin::load_itg_skin_cached(&self.style, requested) {
            self.cache.insert(requested.to_string(), loaded.clone());
            return Some(loaded);
        }

        if let Some(default_cached) = self.cache.get(profile_data::NoteSkin::DEFAULT_NAME) {
            return Some(default_cached.clone());
        }

        if let Ok(default_loaded) =
            noteskin::load_itg_skin_cached(&self.style, profile_data::NoteSkin::DEFAULT_NAME)
        {
            self.cache.insert(
                profile_data::NoteSkin::DEFAULT_NAME.to_string(),
                default_loaded.clone(),
            );
            return Some(default_loaded);
        }

        self.cache.values().next().cloned()
    }
}

#[inline(always)]
const fn preview_col(style: Style) -> usize {
    if style.is_pump() { 3 } else { 2 }
}

fn preview_noteskin_for_choice(
    cache: &mut NoteskinCache,
    choices: &[Choice],
    selected_index: usize,
) -> Option<Arc<Noteskin>> {
    let choice = choices.get(selected_index)?;
    match choice.kind {
        profile_data::ActiveProfile::Guest => None,
        profile_data::ActiveProfile::Local { .. } => cache.get(&choice.noteskin),
    }
}

#[inline(always)]
fn format_total_songs_played(count: u32) -> Arc<str> {
    let count_str = count.to_string();
    if count == 1 {
        tr_fmt(
            "SelectProfile",
            "SongPlayedSingular",
            &[("count", &count_str)],
        )
    } else {
        tr_fmt(
            "SelectProfile",
            "SongPlayedPlural",
            &[("count", &count_str)],
        )
    }
}

#[inline(always)]
fn format_recent_mods(
    speed_mod: &str,
    scroll: profile_data::ScrollOption,
    mini_indicator: profile_data::MiniIndicator,
    noteskin: &profile_data::NoteSkin,
) -> String {
    let mut out = String::new();
    let mut first = true;

    let mut push = |s: &str| {
        if s.is_empty() {
            return;
        }
        if !first {
            out.push_str(", ");
        }
        first = false;
        out.push_str(s);
    };

    push(speed_mod.trim());
    if scroll.contains(profile_data::ScrollOption::Reverse) {
        let s = tr("SelectProfile", "Reverse");
        push(&s);
    }
    if scroll.contains(profile_data::ScrollOption::Split) {
        let s = tr("SelectProfile", "Split");
        push(&s);
    }
    if scroll.contains(profile_data::ScrollOption::Alternate) {
        let s = tr("SelectProfile", "Alternate");
        push(&s);
    }
    if scroll.contains(profile_data::ScrollOption::Cross) {
        let s = tr("SelectProfile", "Cross");
        push(&s);
    }
    if scroll.contains(profile_data::ScrollOption::Centered) {
        let s = tr("SelectProfile", "Centered");
        push(&s);
    }
    let overhead = tr("SelectProfile", "Overhead");
    push(&overhead);
    push(noteskin.as_str());
    let mini_indicator_label = match mini_indicator {
        profile_data::MiniIndicator::None => None,
        profile_data::MiniIndicator::SubtractiveScoring => {
            Some(tr("SelectProfile", "SubtractiveScoring"))
        }
        profile_data::MiniIndicator::PredictiveScoring => {
            Some(tr("SelectProfile", "PredictiveScoring"))
        }
        profile_data::MiniIndicator::PaceScoring => Some(tr("SelectProfile", "PaceScoring")),
        profile_data::MiniIndicator::RivalScoring => Some(tr("SelectProfile", "RivalScoring")),
        profile_data::MiniIndicator::Pacemaker => Some(tr("SelectProfile", "Pacemaker")),
        profile_data::MiniIndicator::StreamProg => Some(tr("SelectProfile", "StreamProgress")),
    };
    if let Some(label) = mini_indicator_label {
        push(&label);
    }
    out
}

fn build_choices(
    guest: crate::views::ProfilePickerEntryView,
    profiles: Vec<crate::views::ProfilePickerEntryView>,
) -> Vec<Choice> {
    let mut out = Vec::with_capacity(profiles.len() + 1);
    let guest_mods = format_recent_mods(
        &guest.speed_mod,
        guest.scroll_option,
        guest.mini_indicator,
        &guest.noteskin,
    );
    let guest_judgment_texture = deadsync_assets::textures::resolve_texture_choice_key(
        guest.judgment.texture_key(),
        deadsync_assets::textures::judgment_texture_choices(),
    );
    out.push(Choice {
        kind: profile_data::ActiveProfile::Guest,
        display_name: tr("SelectProfile", "GuestLabel"),
        avatar_key: None,
        total_songs: Arc::from(""),
        recent_mods: guest_mods.into(),
        noteskin: guest.noteskin,
        judgment: guest.judgment,
        judgment_texture: guest_judgment_texture,
    });
    for profile in profiles {
        let recent_mods = format_recent_mods(
            &profile.speed_mod,
            profile.scroll_option,
            profile.mini_indicator,
            &profile.noteskin,
        );
        let judgment_texture = deadsync_assets::textures::resolve_texture_choice_key(
            profile.judgment.texture_key(),
            deadsync_assets::textures::judgment_texture_choices(),
        );
        out.push(Choice {
            kind: profile_data::ActiveProfile::Local { id: profile.id },
            display_name: profile.display_name.into(),
            avatar_key: profile.avatar_key.map(Arc::from),
            total_songs: format_total_songs_played(profile.total_songs_played),
            recent_mods: recent_mods.into(),
            noteskin: profile.noteskin,
            judgment: profile.judgment,
            judgment_texture,
        });
    }
    out
}

fn selected_index_for(choices: &[Choice], active: profile_data::ActiveProfile) -> usize {
    match active {
        profile_data::ActiveProfile::Guest => 0,
        profile_data::ActiveProfile::Local { id } => choices
            .iter()
            .position(|c| match &c.kind {
                profile_data::ActiveProfile::Local { id: cid } => cid == &id,
                profile_data::ActiveProfile::Guest => false,
            })
            .unwrap_or(0),
    }
}

fn prepared_translation(section: &str, key: &str) -> Arc<str> {
    let text = tr(section, key);
    if !text.as_bytes().contains(&b'&') {
        return text;
    }
    deadlib_present::font::replace_markers(text.as_ref())
        .into_owned()
        .into()
}

fn init_with_profiles(
    view: ProfilePickerView,
    p1_profile: profile_data::ActiveProfile,
    p2_profile: profile_data::ActiveProfile,
) -> State {
    let ProfilePickerView {
        game,
        guest,
        profiles,
        three_key_navigation,
        ..
    } = view;
    let choices = build_choices(guest, profiles);
    let noteskin_cache = NoteskinCache::new(game, choices.len());
    let p1_selected_index = selected_index_for(&choices, p1_profile);
    let p2_selected_index = selected_index_for(&choices, p2_profile);

    let mut state = State {
        active_color_index: color::DEFAULT_COLOR_INDEX,
        fast_switch: false,
        seats: PickerSeats::new([true, false]),
        p1_selected_index,
        p2_selected_index,
        exit_anim: false,
        choices,
        three_key_navigation,
        bg: visual_style_bg::State::new(),
        noteskin_cache,
        model_mesh_cache: RefCell::new(ModelMeshCache::with_capacity(8)),
        join_text: prepared_translation("SelectProfile", "JoinText"),
        waiting_text: prepared_translation("SelectProfile", "WaitingText"),
        p1_preview_noteskin: None,
        p2_preview_noteskin: None,
        preview_time: 0.0,
        preview_beat: 0.0,
        p1_join_pulse_t: JOIN_PULSE_DURATION,
        p2_join_pulse_t: JOIN_PULSE_DURATION,
        p1_shake_t: SHAKE_DUR,
        p2_shake_t: SHAKE_DUR,
        p1_scroll_anim: 0.0,
        p2_scroll_anim: 0.0,
        menu_lr_chord: screen_input::MenuLrChordTracker::default(),
        menu_lr_undo: [0; 2],
    };
    state.p1_preview_noteskin = preview_noteskin_for_choice(
        &mut state.noteskin_cache,
        &state.choices,
        state.p1_selected_index,
    );
    state.p2_preview_noteskin = preview_noteskin_for_choice(
        &mut state.noteskin_cache,
        &state.choices,
        state.p2_selected_index,
    );
    state
}

#[must_use]
pub fn init(view: ProfilePickerView) -> State {
    let mut view = view;
    let [p1, p2] = std::mem::replace(
        &mut view.default_profiles,
        std::array::from_fn(|_| profile_data::ActiveProfile::Guest),
    );
    init_with_profiles(view, p1, p2)
}

#[must_use]
pub fn init_active(
    view: ProfilePickerView,
    active_profiles: [profile_data::ActiveProfile; 2],
) -> State {
    let [p1, p2] = active_profiles;
    init_with_profiles(view, p1, p2)
}

#[must_use]
pub fn init_late_join(
    view: ProfilePickerView,
    joining_side: profile_data::PlayerSide,
    active_profiles: [profile_data::ActiveProfile; 2],
) -> State {
    let mut view = view;
    let defaults = std::mem::replace(
        &mut view.default_profiles,
        std::array::from_fn(|_| profile_data::ActiveProfile::Guest),
    );
    let [p1_active, p2_active] = active_profiles;
    let [p1_default, p2_default] = defaults;
    let p1_profile = match joining_side {
        profile_data::PlayerSide::P1 => p1_default,
        profile_data::PlayerSide::P2 => p1_active,
    };
    let p2_profile = match joining_side {
        profile_data::PlayerSide::P1 => p2_active,
        profile_data::PlayerSide::P2 => p2_default,
    };
    init_with_profiles(view, p1_profile, p2_profile)
}

pub fn set_joined(state: &mut State, p1_joined: bool, p2_joined: bool) {
    state.seats = PickerSeats::new([p1_joined, p2_joined]);
    state.p1_join_pulse_t = JOIN_PULSE_DURATION;
    state.p2_join_pulse_t = JOIN_PULSE_DURATION;

    state.p1_preview_noteskin = preview_noteskin_for_choice(
        &mut state.noteskin_cache,
        &state.choices,
        state.p1_selected_index,
    );
    state.p2_preview_noteskin = preview_noteskin_for_choice(
        &mut state.noteskin_cache,
        &state.choices,
        state.p2_selected_index,
    );
}

#[inline(always)]
pub const fn set_fast_switch(state: &mut State, enabled: bool) {
    state.fast_switch = enabled;
}

/// Configure the overlay for a late-join scenario: the existing player is
/// pre-readied with their current profile, and only `joining_side` needs to
/// pick a profile. Used when a second player presses Start mid-set on a
/// screen with an embedded profile-select overlay.
pub fn enter_late_join(state: &mut State, joining_side: profile_data::PlayerSide) {
    state.seats = PickerSeats::late_join(joining_side);
    (state.p1_join_pulse_t, state.p2_join_pulse_t) = match joining_side {
        profile_data::PlayerSide::P1 => (0.0, JOIN_PULSE_DURATION),
        profile_data::PlayerSide::P2 => (JOIN_PULSE_DURATION, 0.0),
    };

    state.p1_preview_noteskin = preview_noteskin_for_choice(
        &mut state.noteskin_cache,
        &state.choices,
        state.p1_selected_index,
    );
    state.p2_preview_noteskin = preview_noteskin_for_choice(
        &mut state.noteskin_cache,
        &state.choices,
        state.p2_selected_index,
    );
}

pub fn update(state: &mut State, dt: f32) {
    const BPM: f32 = 120.0;
    let dt = dt.max(0.0);
    state.preview_time += dt;
    state.preview_beat += dt * (BPM / 60.0);

    state.p1_join_pulse_t = (state.p1_join_pulse_t + dt).min(JOIN_PULSE_DURATION);
    state.p2_join_pulse_t = (state.p2_join_pulse_t + dt).min(JOIN_PULSE_DURATION);
    state.p1_shake_t = (state.p1_shake_t + dt).min(SHAKE_DUR);
    state.p2_shake_t = (state.p2_shake_t + dt).min(SHAKE_DUR);

    // Decay the name-scroller offset toward 0 (frame-rate independent).
    let scroll_decay = (-dt / SCROLL_TWEEN_TAU).exp();
    state.p1_scroll_anim *= scroll_decay;
    state.p2_scroll_anim *= scroll_decay;
    if state.p1_scroll_anim.abs() < SCROLL_SNAP_EPS {
        state.p1_scroll_anim = 0.0;
    }
    if state.p2_scroll_anim.abs() < SCROLL_SNAP_EPS {
        state.p2_scroll_anim = 0.0;
    }
}

#[must_use]
pub fn in_transition() -> (Vec<Actor>, f32) {
    super::transitions::fade_in_black(TRANSITION_IN_DURATION, 1100)
}

#[must_use]
pub fn out_transition() -> (Vec<Actor>, f32) {
    super::transitions::fade_out_black(TRANSITION_OUT_DURATION, 1200)
}


mod input;
mod render;
mod transform;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "profile_boxes_buffers_perf.rs"]
mod buffers_perf;

pub use input::{InputOutcome, handle_input};
pub use render::{get_actors, push_actors, push_box_actors_with_z, with_screen_view};
#[cfg(test)]
use render::get_box_actors_with_z;
use transform::{
    apply_clip_rect_to_actor, apply_offset_to_actor, apply_z_offset, apply_zoom_to_actor,
    exit_anim_t, exit_zoom, join_pulse_zoom, shake_x,
};
