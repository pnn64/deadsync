//! Generic FSR pad configuration screen.
//!
//! Shows every connected FSR controller side by side as groups of live sensor
//! values and editable thresholds. SMX supplies named L/D/U/R panels; Analog
//! Dance Pad controllers supply every HID button group mapped in firmware.
//! Navigation is keyboard / dedicated-menu-button only, so stepping on the pad
//! to test a sensor never moves the selection.
//!
//! Two views:
//! * **Simple** — one bar per button group, editing every sensor in that group
//!   to a single threshold. This is what you land on.
//! * **Advanced** — press Start on the pad under the cursor to drill into it:
//!   per-sensor thresholds, per-sensor enable/disable, and the "Extra Advanced"
//!   pad-level controls (auto-recalibration, panel debounce).

use crate::SimplyLoveEffect as ThemeEffect;
use crate::act;
use crate::color;
use crate::screens::Screen;
use crate::screens::components::shared::visual_style_bg;
use crate::screens::input as screen_input;
use deadlib_platform::input::{KeyCode, RawKeyboardEvent};
use deadlib_present::actors::{Actor, TextContent};
use deadlib_present::space::{screen_center_x, screen_center_y, screen_height, screen_width};
use deadsync_core::input::InputSource;
use deadsync_input::fsr::{
    BackendKind, ButtonLabel, ButtonView, HostPadAction, PadDeviceId, PadView, SensorView,
    ValueCurve,
};
use deadsync_input::{InputEvent, VirtualAction};
use deadlib_collection::SmallVec;
use std::time::Duration;

mod editing;
mod host;
mod input;
mod paging;
mod render;
mod widgets;
#[cfg(test)]
mod tests;

pub use input::{
    apply_edit, begin_profiles, begin_rename, begin_save, delete_key, handle_input,
    handle_raw_key_event, handle_raw_key_event_with_modifiers, is_profiles_mode, is_saving,
    reset_modes, save_key_input, save_name_nonempty, selected_device, selected_profile_name,
    set_managed_active, set_profiles, set_save_available, take_save, toggle_save_default,
};
pub use render::{build_content, get_actors, push_actors, push_content};

use editing::*;
use input::*;
#[cfg(test)]
use render::*;
use widgets::*;

pub type PadCommand = deadsync_theme::service_screens::PadCommand<PadDeviceId, HostPadAction>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditResult {
    Handled,
    ExitToParent,
    SaveRequested,
    ApplyProfile,
    SetDefaultProfile,
}

#[derive(Clone, Debug, Default)]
pub struct SaveDraft {
    pub name: String,
    pub set_default: bool,
    pub rename_of: Option<String>,
}

pub type ProfileListEntry = deadsync_theme::views::PadProfileEntry;

pub use deadsync_theme::service_screens::PadFilter;

/// Which of a load-cell button's two thresholds a Simple-view cursor stop
/// edits. Pads without a separate release threshold only use `Press`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThresholdKind {
    /// The trigger (high) threshold: the panel activates above it.
    Press,
    /// The release (low) threshold: the panel deactivates below it.
    Release,
}

const TRANSITION_IN_DURATION: f32 = 0.4;
const TRANSITION_OUT_DURATION: f32 = 0.4;
const THRESHOLD_STEP: u16 = 5;

/// Holding a direction keeps stepping: nothing repeats during the initial
/// delay, then repeats start at the opening interval and each one shortens
/// the next by the acceleration factor down to the floor, so a long sweep
/// speeds up without making the first few steps twitchy.
const HOLD_REPEAT_INITIAL_DELAY: Duration = Duration::from_millis(300);
const HOLD_REPEAT_INTERVAL_START: Duration = Duration::from_millis(120);
const HOLD_REPEAT_ACCEL: f32 = 0.88;
const HOLD_REPEAT_INTERVAL_MIN: Duration = Duration::from_millis(30);

/// Gap the press/release lock keeps between a load-cell panel's thresholds,
/// matching the official SMX config tool's two-thumb slider (`MinimumDistance`).
const LOCKED_THRESHOLD_GAP: u16 = 10;
/// Minimum gap with the lock off: release must always stay below press.
const UNLOCKED_THRESHOLD_GAP: u16 = 1;

// Debounce editing (microseconds). Displayed as decimal milliseconds.
const DEBOUNCE_DEFAULT_US: u16 = 4000;
const DEBOUNCE_MIN_US: u16 = 500;
const DEBOUNCE_MAX_US: u16 = 25000;
const DEBOUNCE_STEP_US: u16 = 1000; // coarse = 1.0 ms
const DEBOUNCE_FINE_US: u16 = 100; //  fine = 0.1 ms

// ── Simple-view bar geometry ──
const BAR_WIDTH: f32 = 48.0;
const BAR_GAP: f32 = 24.0;
const BAR_HEIGHT: f32 = 140.0;
const PAD_GAP: f32 = 70.0;
const PANEL_PAD_X: f32 = 17.0;
const SCREEN_PAD_X: f32 = 20.0;
#[cfg(test)]
const FIXTURE_BUTTON_COUNT: usize = 4;

// ── Advanced-view geometry ──
const ADV_BAR_W: f32 = 20.0;
const ADV_BAR_GAP: f32 = 6.0;
const ADV_GROUP_GAP: f32 = 44.0;
const ADV_BAR_HEIGHT: f32 = 138.0;
const ADV_TOP_Y: f32 = 132.0;

const PANEL_BG: [f32; 4] = [0.0, 0.0, 0.0, 0.68];
const PANEL_BORDER_H: f32 = 3.0;
/// Muted background of an unfilled bar.
const TRACK_COLOR: [f32; 4] = [0.12, 0.12, 0.16, 0.85];
/// Fill color when the panel is currently activated (real pad input state).
const ACTIVE_FILL: [f32; 4] = [0.30, 0.95, 0.45, 0.95];
/// The activation-threshold line.
const THRESHOLD_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
/// Highlight color for the currently selected bar's text (reads on black and green).
const SELECTED_TEXT: [f32; 4] = [1.0, 0.55, 0.1, 1.0];
/// Selected-highlight color while the press/release lock is off: red, to read
/// as an "at your own risk" state (the thresholds can get arbitrarily close).
const LOCK_OFF_TEXT: [f32; 4] = [1.0, 0.25, 0.2, 1.0];
/// Caution color for the Extra Advanced section.
const CAUTION_TEXT: [f32; 4] = [1.0, 0.45, 0.2, 1.0];
/// "On" color for enable / auto-recal indicators.
const ON_TEXT: [f32; 4] = [0.30, 0.95, 0.45, 1.0];
/// Dimmed color for an "off" / disabled indicator.
const OFF_TEXT: [f32; 4] = [0.6, 0.6, 0.65, 0.9];

struct Theme {
    frame: [f32; 4],
    fill_idle: [f32; 4],
}

/// Max length of a saved pad-config profile name.
const MAX_PROFILE_NAME_LEN: usize = 24;

#[derive(Default)]
pub struct State {
    calibration_armed: Option<PadDeviceId>,
    pub active_color_index: i32,
    fsr_enabled: bool,
    pads: Vec<PadView>,
    /// Flat cursor index into `simple_slots` (one slot per editable threshold:
    /// single-threshold buttons get one, load-cell buttons get release + press).
    selected: usize,
    /// When true, the press/release lock is off: load-cell threshold edits only
    /// keep release below press instead of `LOCKED_THRESHOLD_GAP` apart.
    /// (Inverted so the lock defaults to ON, like the official tool.)
    threshold_lock_off: bool,
    /// When set, the Advanced view is open for this specific pad.
    advanced: Option<PadDeviceId>,
    /// Focus index into the Advanced view's focusable targets.
    adv_sel: usize,
    /// Queued edits drained by the app loop each frame.
    pending: Vec<PadCommand>,
    /// When set, the "save this pad as a profile" name-entry box is open.
    saving: Option<SaveDraft>,
    /// Whether the cursor pad can be saved to a profile (set by the app: true
    /// only in-session when the cursor pad maps to a local profile).
    save_available: bool,
    /// Whether `DeadSync` is currently managing pad config (set by the app). When
    /// true on the standalone screen, direct edits are transient (re-applied on
    /// launch / profile / pad change), so we caption the screen to point the user
    /// at the Song Select profile flow.
    managed_active: bool,
    /// When true, the "Profiles" management list is open over the current view.
    profiles_mode: bool,
    /// The cursor pad's saved configs (pushed by the app, like `set_pads`).
    profiles: Vec<ProfileListEntry>,
    /// Profiles-list cursor: 0 = "save current as new", 1.. = saved configs.
    profiles_sel: usize,
    /// Delete needs a second press to confirm; this arms the first one.
    delete_armed: bool,
    /// Screen to return to on Back. Set when navigating in; defaults to Options.
    return_screen: Option<Screen>,
    filter: PadFilter,
    bg: visual_style_bg::State,
    /// The directional control being held, for hold-to-repeat (see `update`).
    held: Option<HeldNav>,
    /// Up / Down currently held, for the Up+Down "tare" chord.
    raise_held: bool,
    lower_held: bool,
    /// Load-cell pair before the first chord key steps it. The second key
    /// must not preserve an accidental drag of the unfocused threshold.
    tare_pair: Option<ThresholdPairSnapshot>,
}

#[derive(Clone, Copy)]
struct ThresholdPairSnapshot {
    device: PadDeviceId,
    button: usize,
    kind: ThresholdKind,
    press: u16,
    release: u16,
}

/// A held directional control and its repeat timer.
#[derive(Clone, Copy)]
struct HeldNav {
    ui: UiAction,
    /// Shift state captured at the press; repeats reuse it.
    fine: bool,
    held_for: Duration,
    next_repeat_at: Duration,
    /// Interval to the next repeat; shrinks with each one.
    interval: Duration,
}

/// Set where Back returns to (e.g. Song Select when opened from its menu).
pub const fn set_return_screen(state: &mut State, screen: Screen) {
    state.return_screen = Some(screen);
}

/// Set which pads to show (defaults to all). Apply before the next `set_pads`.
pub const fn set_filter(state: &mut State, filter: PadFilter) {
    state.filter = filter;
}

#[must_use]
pub fn init() -> State {
    State::default()
}

/// Apply the shell-owned FSR feature policy to input and presentation.
pub const fn set_fsr_enabled(state: &mut State, enabled: bool) {
    state.fsr_enabled = enabled;
    if !enabled {
        state.calibration_armed = None;
        clear_hold(state);
    }
}

/// Replace the live pad snapshot (called by the app loop each frame while this
/// screen is active), applying the active pad filter. Keeps selections in range.
pub fn set_pads(state: &mut State, mut pads: Vec<PadView>) {
    let had_serial_pad = has_serial_pad(state);
    pads.retain(|p| match state.filter {
        PadFilter::All => true,
        // FSRio has no player-side assignment; its placeholder side must not
        // hide connected controllers when only P2 is joined.
        PadFilter::Sides { .. }
            if !matches!(p.device_id.backend, BackendKind::Smx | BackendKind::Reflex) =>
        {
            true
        }
        PadFilter::Sides { p1, p2 } => {
            if p.is_p2_side {
                p2
            } else {
                p1
            }
        }
    });
    state.pads = pads;
    if had_serial_pad != has_serial_pad(state) {
        clear_hold(state);
    }

    let total = total_bars(state);
    if total == 0 {
        state.selected = 0;
        clear_hold(state);
    } else if state.selected >= total {
        state.selected = total - 1;
    }

    // Drop back to Simple if the Advanced pad disappeared; otherwise clamp the
    // Advanced focus against the (possibly changed) target list.
    match state.advanced {
        Some(dev) if pad_index(state, dev).is_some() => {
            let n = advanced_targets(state).len();
            if n == 0 {
                state.advanced = None;
                state.adv_sel = 0;
                clear_hold(state);
            } else if state.adv_sel >= n {
                state.adv_sel = n - 1;
            }
        }
        Some(_) => {
            state.advanced = None;
            state.adv_sel = 0;
            clear_hold(state);
        }
        None => {}
    }
}

/// Temporarily hand the live snapshot storage back to the shell so the next
/// hardware poll can refill the same allocation.
pub fn take_pads(state: &mut State) -> Vec<PadView> {
    std::mem::take(&mut state.pads)
}

/// Drain queued edits so the app loop can apply them to hardware.
pub fn take_commands(state: &mut State) -> Vec<PadCommand> {
    std::mem::take(&mut state.pending)
}

/// Advance hold-to-repeat: a held direction re-fires after an initial delay,
/// then at an accelerating cadence, in the Simple / Advanced views and the profiles
/// list. The name box ignores the hold (its Up/Down is a toggle).
pub fn update(state: &mut State, dt: f32) -> Option<ThemeEffect> {
    tick_hold_repeat(state, dt);
    None
}

fn tick_hold_repeat(state: &mut State, dt: f32) {
    if state.saving.is_some() {
        return;
    }
    let Some(held) = state.held.as_mut() else {
        return;
    };
    if !screen_input::advance_hold_repeat(
        &mut held.held_for,
        &mut held.next_repeat_at,
        held.interval,
        dt,
    ) {
        return;
    }
    held.interval = held
        .interval
        .mul_f32(HOLD_REPEAT_ACCEL)
        .max(HOLD_REPEAT_INTERVAL_MIN);
    let (ui, fine) = (held.ui, held.fine);
    if state.profiles_mode {
        profiles_nav(state, ui);
    } else {
        perform_ui_action(state, ui, fine);
    }
}

#[must_use]
pub const fn in_transition() -> (Vec<Actor>, f32) {
    (Vec::new(), TRANSITION_IN_DURATION)
}

#[must_use]
pub const fn out_transition() -> (Vec<Actor>, f32) {
    (Vec::new(), TRANSITION_OUT_DURATION)
}

