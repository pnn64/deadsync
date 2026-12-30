use crate::SimplyLoveEffect as ThemeEffect;
use crate::act;
use crate::color;
use crate::effects::{
    SimplyLoveConfigRequest, SimplyLoveMappingsConfigRequest, SimplyLoveRuntimeRequest,
};
use crate::fonts::machine_font_key;
use crate::screens::Screen;
use crate::screens::components::shared::screen_bar::{ScreenBarPosition, ScreenBarTitlePlacement};
use crate::screens::components::shared::{screen_bar, transitions, visual_style_bg};
use crate::screens::input as screen_input;
use crate::views::MappingsRuntimeView;
use deadlib_assets::AssetView;
use deadlib_platform::input::KeyCode;
use deadlib_platform::input::PadEvent;
use deadlib_platform::input::RawKeyboardEvent;
use deadlib_present::actors::{Actor, TextContent};
use deadlib_present::font;
use deadlib_present::space::{screen_height, screen_width, widescale};
use deadsync_config::theme::GameFlag;
use deadsync_core::input::InputSource;
use deadsync_input::{
    GamepadCodeBinding, InputBinding, InputEvent, Keymap, VirtualAction,
    clamp_input_debounce_seconds, cleared_keymap, editable_key_binding_slot_indices,
    protected_default_key_for_action, updated_keymap_unique_gamepad,
    updated_keymap_unique_keyboard,
};
use deadsync_theme::FontRole;
use std::sync::Arc;
use std::time::{Duration, Instant};

/* ---------------------------- transitions ---------------------------- */
const TRANSITION_IN_DURATION: f32 = 0.4;
const TRANSITION_OUT_DURATION: f32 = 0.4;

/* -------------------------- hold-to-scroll timing ------------------------- */
const NAV_INITIAL_HOLD_DELAY: Duration = Duration::from_millis(300);
const NAV_REPEAT_SCROLL_INTERVAL: Duration = Duration::from_millis(50);

const CHANGE_SFX: &str = "assets/sounds/change.ogg";
const CHANGE_VALUE_SFX: &str = "assets/sounds/change_value.ogg";
const START_SFX: &str = "assets/sounds/start.ogg";

/* --------------------------- layout constants ---------------------------- */
/// Bars in `screen_bar.rs` use 32.0 px height.
const BAR_H: f32 = 32.0;

/// Screen-space margins (pixels, not scaled)
const LEFT_MARGIN_PX: f32 = 33.0;
const RIGHT_MARGIN_PX: f32 = 25.0;
const FIRST_ROW_TOP_MARGIN_PX: f32 = 18.0;
const BOTTOM_MARGIN_PX: f32 = 0.0;

/// Unscaled spec constants (we’ll uniformly scale).
const VISIBLE_ROWS: usize = 10;
const ROW_H: f32 = 33.0;
const ROW_GAP: f32 = 2.5;

/// Base widths (unscaled) for our custom layout.
const SIDE_W_BASE: f32 = 260.0;
const DESC_W_BASE: f32 = 260.0;
const SIDE_GAP_BASE: f32 = 35.0;
/// Extra vertical padding so the mappings table sits well below the top screen bar.
const TABLE_TOP_EXTRA_PX: f32 = 32.0;
/// Vertical offset (in px, unscaled) from the first row to the column headers
/// ("Primary / Secondary / Default"). Smaller values move these closer to the
/// items table; larger values push them upward toward the top bar.
const COLUMN_HEADER_OFFSET_PX: f32 = 7.0;
/// Vertical gap (in px, unscaled) between the Player labels ("Player 1/2")
/// and the column headers beneath them. Adjust this to move the Player labels
/// up or down together relative to the column header row.
const PLAYER_HEADER_GAP_PX: f32 = 19.0;

const DESC_BODY_ZOOM: f32 = 1.0;

/// Cursor tween duration for vertical movement.
const CURSOR_TWEEN_SECONDS: f32 = 0.1;

/// Spacing between inline items (for cursor ring sizing).
const INLINE_SPACING: f32 = 15.75;

#[inline(always)]
const fn invalid_capture_key(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::F1
            | KeyCode::F2
            | KeyCode::F3
            | KeyCode::F4
            | KeyCode::F5
            | KeyCode::F6
            | KeyCode::F7
            | KeyCode::F8
            | KeyCode::F9
            | KeyCode::F10
            | KeyCode::F11
            | KeyCode::F12
    )
}

const COMMON_MAPPING_ROWS: usize = 12;
const DANCE_MAPPING_ROWS: usize = COMMON_MAPPING_ROWS + 6;
const PUMP_MAPPING_ROWS: usize = COMMON_MAPPING_ROWS + 5;

const fn mapping_row_count(game: GameFlag) -> usize {
    match game {
        GameFlag::Dance => DANCE_MAPPING_ROWS,
        GameFlag::Pump => PUMP_MAPPING_ROWS,
    }
}

const fn mapping_label(game: GameFlag, row_idx: usize) -> &'static str {
    match row_idx {
        0 => "MenuLeft",
        1 => "MenuRight",
        2 => "MenuUp",
        3 => "MenuDown",
        4 => "Start",
        5 => "Select",
        6 => "Back",
        7 => "Restart",
        8 => "Insert Coin",
        9 => "Operator",
        10 => "EffectUp",
        11 => "EffectDown",
        12..=17 => match (game, row_idx - COMMON_MAPPING_ROWS) {
            (GameFlag::Dance, 0) => "Left",
            (GameFlag::Dance, 1) => "Right",
            (GameFlag::Dance, 2) => "Up",
            (GameFlag::Dance, 3) => "Down",
            (GameFlag::Dance, 4) => "UpLeft",
            (GameFlag::Dance, 5) => "UpRight",
            (GameFlag::Pump, 0) => "UpLeft",
            (GameFlag::Pump, 1) => "UpRight",
            (GameFlag::Pump, 2) => "Center",
            (GameFlag::Pump, 3) => "DownLeft",
            (GameFlag::Pump, 4) => "DownRight",
            _ => "",
        },
        _ => "",
    }
}

/// Map each visual row to the underlying virtual actions for P1/P2.
#[inline(always)]
const fn row_actions(
    game: GameFlag,
    row_idx: usize,
) -> (Option<VirtualAction>, Option<VirtualAction>) {
    use VirtualAction::{
        p1_back, p1_center, p1_coin, p1_down, p1_left, p1_menu_down, p1_menu_left, p1_menu_right,
        p1_menu_up, p1_operator, p1_restart, p1_right, p1_select, p1_start, p1_up, p2_back,
        p2_center, p2_coin, p2_down, p2_left, p2_menu_down, p2_menu_left, p2_menu_right,
        p2_menu_up, p2_operator, p2_restart, p2_right, p2_select, p2_start, p2_up,
    };
    match row_idx {
        // Menu navigation
        0 => (Some(p1_menu_left), Some(p2_menu_left)),
        1 => (Some(p1_menu_right), Some(p2_menu_right)),
        2 => (Some(p1_menu_up), Some(p2_menu_up)),
        3 => (Some(p1_menu_down), Some(p2_menu_down)),
        // System buttons
        4 => (Some(p1_start), Some(p2_start)),
        5 => (Some(p1_select), Some(p2_select)),
        6 => (Some(p1_back), Some(p2_back)),
        7 => (Some(p1_restart), Some(p2_restart)),
        8 => (Some(p1_coin), Some(p2_coin)),
        // Operator
        9 => (Some(p1_operator), Some(p2_operator)),
        // EffectUp/EffectDown are reserved for future expansion.
        10 => (None, None),
        11 => (None, None),
        12..=17 => match (game, row_idx - COMMON_MAPPING_ROWS) {
            (GameFlag::Dance, 0) => (Some(p1_left), Some(p2_left)),
            (GameFlag::Dance, 1) => (Some(p1_right), Some(p2_right)),
            (GameFlag::Dance, 2) => (Some(p1_up), Some(p2_up)),
            (GameFlag::Dance, 3) => (Some(p1_down), Some(p2_down)),
            (GameFlag::Dance, 4 | 5) => (None, None),
            // The Pump chart lane order is DownLeft, UpLeft, Center,
            // UpRight, DownRight. These aliases preserve that order in the
            // existing compact VirtualAction representation.
            (GameFlag::Pump, 0) => (Some(p1_down), Some(p2_down)),
            (GameFlag::Pump, 1) => (Some(p1_up), Some(p2_up)),
            (GameFlag::Pump, 2) => (Some(p1_center), Some(p2_center)),
            (GameFlag::Pump, 3) => (Some(p1_left), Some(p2_left)),
            (GameFlag::Pump, 4) => (Some(p1_right), Some(p2_right)),
            _ => (None, None),
        },
        _ => (None, None),
    }
}

#[inline(always)]
fn ease_out_cubic(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    let u = 1.0 - clamped;
    (u * u).mul_add(-u, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavDirection {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavWrap {
    Wrap,
    Clamp,
}

/// Which slot (player + primary/secondary) is currently focused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveSlot {
    P1Primary,
    P1Secondary,
    P2Primary,
    P2Secondary,
}

#[inline(always)]
#[must_use]
pub const fn active_slot_next(slot: ActiveSlot) -> ActiveSlot {
    use ActiveSlot::{P1Primary, P1Secondary, P2Primary, P2Secondary};
    match slot {
        P1Primary => P1Secondary,
        P1Secondary => P2Primary,
        P2Primary => P2Secondary,
        P2Secondary => P1Primary,
    }
}

#[inline(always)]
#[must_use]
pub const fn active_slot_prev(slot: ActiveSlot) -> ActiveSlot {
    use ActiveSlot::{P1Primary, P1Secondary, P2Primary, P2Secondary};
    match slot {
        P1Primary => P2Secondary,
        P1Secondary => P1Primary,
        P2Primary => P1Secondary,
        P2Secondary => P2Primary,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ThreeKeyFocus {
    #[default]
    Row,
    Slot,
}

struct MappingRowText {
    p1_primary: TextContent,
    p1_secondary: TextContent,
    p2_primary: TextContent,
    p2_secondary: TextContent,
    p1_default: TextContent,
    p2_default: TextContent,
}

/// Retained binding labels owned by the mappings screen on the game thread.
///
/// The cache lives for one screen, has exactly one entry per mapping row, and
/// is fully warmed at init. A keymap edit rebuilds all 17-18 bounded entries;
/// stable frames cannot miss or evict. Destruction happens with the screen,
/// and the worst-case frame cost is cloning six inline/shared text handles per
/// visible row.
struct MappingText {
    rows: Box<[MappingRowText]>,
}

impl MappingText {
    fn new(game: GameFlag, keymap: &Keymap) -> Self {
        let rows = (0..mapping_row_count(game))
            .map(|row_idx| {
                let [
                    p1_primary,
                    p1_secondary,
                    p2_primary,
                    p2_secondary,
                    p1_default,
                    p2_default,
                ] = mapping_row_strings(game, keymap, row_idx);
                MappingRowText {
                    p1_primary: retained_text(p1_primary),
                    p1_secondary: retained_text(p1_secondary),
                    p2_primary: retained_text(p2_primary),
                    p2_secondary: retained_text(p2_secondary),
                    p1_default: retained_text(p1_default),
                    p2_default: retained_text(p2_default),
                }
            })
            .collect();
        Self { rows }
    }
}

pub struct State {
    pub active_color_index: i32,
    runtime: MappingsRuntimeView,
    mapping_text: MappingText,
    bg: visual_style_bg::State,
    /// Mapping rows followed by the Exit row.
    selected_row: usize,
    prev_selected_row: usize,
    active_slot: ActiveSlot,
    nav_key_held_direction: Option<NavDirection>,
    nav_key_held_since: Option<Instant>,
    nav_key_last_scrolled_at: Option<Instant>,
    // Vertical tween when changing selected row
    cursor_row_anim_from_y: f32,
    cursor_row_anim_t: f32,
    cursor_row_anim_from_row: Option<usize>,
    // Horizontal tween when changing active slot within a row
    slot_anim_from: ActiveSlot,
    slot_anim_to: ActiveSlot,
    slot_anim_t: f32,
    // Capture state: when true, the active slot's value pulses and
    // navigation is locked until a non-default key is pressed.
    capture_active: bool,
    capture_row: Option<usize>,
    capture_slot: Option<ActiveSlot>,
    capture_pulse_t: f32,
    capture_ignore_until: Option<Instant>,
    capture_keyboard_arming_key: Option<KeyCode>,
    three_key_focus: ThreeKeyFocus,
    menu_lr_chord: screen_input::MenuLrChordTracker,
    menu_lr_undo_row: i8,
    menu_lr_undo_slot: Option<ActiveSlot>,
}

#[must_use]
pub fn init(runtime: MappingsRuntimeView) -> State {
    let mapping_text = MappingText::new(runtime.game, &runtime.keymap);
    State {
        active_color_index: color::DEFAULT_COLOR_INDEX,
        runtime,
        mapping_text,
        bg: visual_style_bg::State::new(),
        selected_row: 0,
        prev_selected_row: 0,
        active_slot: ActiveSlot::P1Primary,
        nav_key_held_direction: None,
        nav_key_held_since: None,
        nav_key_last_scrolled_at: None,
        cursor_row_anim_from_y: 0.0,
        cursor_row_anim_t: 1.0,
        cursor_row_anim_from_row: None,
        slot_anim_from: ActiveSlot::P1Primary,
        slot_anim_to: ActiveSlot::P1Primary,
        slot_anim_t: 1.0,
        capture_active: false,
        capture_row: None,
        capture_slot: None,
        capture_pulse_t: 0.0,
        capture_ignore_until: None,
        capture_keyboard_arming_key: None,
        three_key_focus: ThreeKeyFocus::Row,
        menu_lr_chord: screen_input::MenuLrChordTracker::default(),
        menu_lr_undo_row: 0,
        menu_lr_undo_slot: None,
    }
}

#[must_use]
pub fn in_transition() -> (Vec<Actor>, f32) {
    transitions::fade_in_black(TRANSITION_IN_DURATION, 1100)
}

#[must_use]
pub fn out_transition() -> (Vec<Actor>, f32) {
    transitions::fade_out_black(TRANSITION_OUT_DURATION, 1200)
}


mod input;
mod render;
#[cfg(test)]
mod tests;

pub use input::{handle_input, handle_raw_key_event, handle_raw_pad_event, update};
use input::total_rows;
#[cfg(test)]
use input::{begin_capture, keymap_raw_nav_action, repeat_navigation};
pub use render::{get_actors, push_actors};
use render::{mapping_row_strings, retained_text};
