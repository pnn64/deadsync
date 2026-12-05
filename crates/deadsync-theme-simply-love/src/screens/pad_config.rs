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

mod host;
mod paging;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadCommand {
    SensorThresholdPair {
        device: PadDeviceId,
        button: usize,
        sensor: usize,
        press: u16,
        release: u16,
    },
    HostControl {
        device: PadDeviceId,
        action: HostPadAction,
    },
    Threshold {
        device: PadDeviceId,
        button: usize,
        sensor: Option<usize>,
        value: u16,
    },
    ThresholdPair {
        device: PadDeviceId,
        button: usize,
        press: u16,
        release: u16,
    },
    SensorEnabled {
        device: PadDeviceId,
        button: usize,
        sensor: usize,
        enabled: bool,
    },
    AutoRecalibration {
        device: PadDeviceId,
        enabled: bool,
    },
    Debounce {
        device: PadDeviceId,
        micros: u16,
    },
}

impl PadCommand {
    #[inline(always)]
    #[must_use]
    pub const fn device(self) -> PadDeviceId {
        match self {
            Self::SensorThresholdPair { device, .. }
            | Self::HostControl { device, .. }
            | Self::Threshold { device, .. }
            | Self::ThresholdPair { device, .. }
            | Self::SensorEnabled { device, .. }
            | Self::AutoRecalibration { device, .. }
            | Self::Debounce { device, .. } => device,
        }
    }
}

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

#[derive(Clone, Copy, Default)]
pub enum PadFilter {
    #[default]
    All,
    Sides {
        p1: bool,
        p2: bool,
    },
}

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

/// `fine` (Shift held) makes adjustments use the fine step instead of coarse.
pub fn handle_input(state: &mut State, ev: &InputEvent, fine: bool) -> ThemeEffect {
    // FSR support off → the screen shows a disabled message (see build_content), so
    // don't let directional input edit the (possibly stale) pad snapshot; only Back
    // exits. Without this, edits made here queue and then apply the next time FSRs
    // are re-enabled.
    if !state.fsr_enabled {
        if ev.pressed && is_back(ev.action) {
            return ThemeEffect::Navigate(state.return_screen.unwrap_or(Screen::Options));
        }
        return ThemeEffect::None;
    }
    match apply_edit(state, ev, fine) {
        EditResult::ExitToParent => {
            ThemeEffect::Navigate(state.return_screen.unwrap_or(Screen::Options))
        }
        // Saving and profile management are only reachable from the in-session
        // overlay; the standalone Options screen never enters them, so the
        // non-exit results are all inert here.
        EditResult::Handled
        | EditResult::SaveRequested
        | EditResult::ApplyProfile
        | EditResult::SetDefaultProfile => ThemeEffect::None,
    }
}

/// Apply an edit for a press. Shared by the full screen and the Song Select
/// overlay. Returns whether Back at the top level asked to exit.
pub fn apply_edit(state: &mut State, ev: &InputEvent, fine: bool) -> EditResult {
    // Only keyboard or dedicated menu controls drive the UI; ignore raw pad
    // panels so testing a sensor doesn't move the cursor or change values.
    if (ev.source == InputSource::Gamepad || has_serial_pad(state)) && !is_menu_control(ev.action) {
        return EditResult::Handled;
    }
    if !ev.pressed {
        note_release(state, ev.action);
        return EditResult::Handled;
    }
    state.calibration_armed = None;

    // Name-entry box for saving the selected pad as a profile (text comes via
    // the raw-key path; here we handle the menu controls).
    if state.saving.is_some() {
        if is_back(ev.action) {
            state.saving = None;
        } else if is_start(ev.action) || is_select(ev.action) {
            if state
                .saving
                .as_ref()
                .is_some_and(|d| !d.name.trim().is_empty())
            {
                return EditResult::SaveRequested;
            }
        } else if matches!(
            ui_action(ev.action),
            Some(UiAction::Raise | UiAction::Lower)
        ) && let Some(d) = state.saving.as_mut()
        {
            d.set_default = !d.set_default;
        }
        return EditResult::Handled;
    }

    // Profiles management list (opened with Select from Simple/Advanced).
    if state.profiles_mode {
        return apply_profiles_edit(state, ev);
    }

    let total = total_bars(state);
    if total == 0 {
        // Allow Back to leave even with nothing connected.
        if is_back(ev.action) {
            return EditResult::ExitToParent;
        }
        return EditResult::Handled;
    }

    // Directional presses (both views): track the hold for repeat, and detect
    // the Up+Down chord, whose second key tares the focused threshold to the
    // live reading instead of stepping it.
    if let Some(ui) = ui_action(ev.action) {
        apply_direction_press(state, ui, fine);
        return EditResult::Handled;
    }

    if let Some(dev) = state.advanced {
        if is_back(ev.action) {
            state.advanced = None;
            state.adv_sel = 0;
            clear_hold(state);
        } else if is_start(ev.action) {
            toggle_advanced_focused(state, dev);
        }
        return EditResult::Handled;
    }

    // Simple view.
    if is_back(ev.action) {
        clear_hold(state);
        return EditResult::ExitToParent;
    }
    if is_start(ev.action) {
        // Start drills into Advanced; on Simple-only load-cell pads it instead
        // toggles the press/release lock.
        let cursor_pad = selected_slot(state).and_then(|s| state.pads.get(s.pad));
        match cursor_pad {
            Some(p) if p.supports_advanced => enter_advanced(state),
            Some(p) if pad_has_release(p) => state.threshold_lock_off = !state.threshold_lock_off,
            _ => {}
        }
        return EditResult::Handled;
    }
    EditResult::Handled
}

/// Run one directional action in whichever view is open. Shared by a press
/// and its hold-repeats.
fn perform_ui_action(state: &mut State, ui: UiAction, fine: bool) {
    let total = total_bars(state);
    if total == 0 {
        return;
    }
    if let Some(dev) = state.advanced {
        perform_advanced_ui_action(state, dev, ui, fine);
        return;
    }
    let step = if fine { 1 } else { i32::from(THRESHOLD_STEP) };
    match ui {
        UiAction::PrevBar => state.selected = (state.selected + total - 1) % total,
        UiAction::NextBar => state.selected = (state.selected + 1) % total,
        UiAction::Raise => adjust_simple_threshold(state, step),
        UiAction::Lower => adjust_simple_threshold(state, -step),
    }
}

/// Only a fresh Up/Down press can complete the tare chord. Horizontal input
/// keeps navigating, even while both chord keys remain held.
fn apply_direction_press(state: &mut State, ui: UiAction, fine: bool) {
    let fresh = match ui {
        UiAction::Raise => !std::mem::replace(&mut state.raise_held, true),
        UiAction::Lower => !std::mem::replace(&mut state.lower_held, true),
        UiAction::PrevBar | UiAction::NextBar => false,
    };
    let vertical = matches!(ui, UiAction::Raise | UiAction::Lower);
    if vertical && state.raise_held && state.lower_held {
        // A chord is a one-shot: neither key keeps stepping afterwards, even
        // if they are released one at a time.
        state.held = None;
        if fresh {
            tare_focused(state);
        }
        return;
    }
    state.tare_pair = if vertical {
        focused_threshold_pair(state)
    } else {
        None
    };
    begin_hold(state, ui, fine);
    perform_ui_action(state, ui, fine);
}

fn focused_threshold_pair(state: &State) -> Option<ThresholdPairSnapshot> {
    if state.advanced.is_some() {
        return None;
    }
    let slot = selected_slot(state)?;
    let pad = state.pads.get(slot.pad)?;
    let bar = &pad.buttons[slot.button];
    let (press, release) = pending_threshold_pair(state, pad.device_id, slot.button)
        .unwrap_or((bar.aggregate_threshold, bar.release_threshold?));
    Some(ThresholdPairSnapshot {
        device: pad.device_id,
        button: slot.button,
        kind: slot.kind,
        press,
        release,
    })
}

/// (Re)start the hold-repeat timer for a directional press.
fn begin_hold(state: &mut State, ui: UiAction, fine: bool) {
    let mut held = HeldNav {
        ui,
        fine,
        held_for: Duration::ZERO,
        next_repeat_at: HOLD_REPEAT_INITIAL_DELAY,
        interval: HOLD_REPEAT_INTERVAL_START,
    };
    screen_input::reset_hold_repeat(
        &mut held.held_for,
        &mut held.next_repeat_at,
        HOLD_REPEAT_INITIAL_DELAY,
    );
    state.held = Some(held);
}

fn note_release(state: &mut State, action: VirtualAction) {
    let Some(ui) = ui_action(action) else {
        return;
    };
    match ui {
        UiAction::Raise => state.raise_held = false,
        UiAction::Lower => state.lower_held = false,
        UiAction::PrevBar | UiAction::NextBar => {}
    }
    if state.held.is_some_and(|h| h.ui == ui) {
        state.held = None;
        state.tare_pair = None;
    }
    if !state.raise_held && !state.lower_held {
        state.tare_pair = None;
    }
}

/// Forget any held direction (view change, modal open, screen exit).
const fn clear_hold(state: &mut State) {
    state.held = None;
    state.raise_held = false;
    state.lower_held = false;
    state.tare_pair = None;
}

/// Snap the focused threshold(s) to the live reading ("tare": put a reference
/// weight on a panel, then press Up+Down, or `0` on a keyboard). Simple view: every sensor of the
/// cursor panel goes to its own reading on per-sensor pads; on load-cell pads
/// the focused side of the press/release pair goes to the panel's reading,
/// with the lock dragging the partner as usual. Advanced view: the focused
/// sensor alone. Clamped to the editable range like any edit.
fn tare_focused(state: &mut State) -> bool {
    if state.saving.is_some() || state.profiles_mode {
        return false;
    }
    if selected_device(state)
        .and_then(|dev| pad_by_device(state, dev))
        .is_some_and(|pad| !pad.thresholds_editable)
    {
        return false;
    }
    let original_pair = state.tare_pair.take();
    if let Some(dev) = state.advanced {
        let targets = advanced_targets(state);
        let Some(
            &(AdvTarget::Sensor { button, sensor } | AdvTarget::SensorRelease { button, sensor }),
        ) = targets.get(state.adv_sel)
        else {
            return false;
        };
        let Some(sv) = pad_by_device(state, dev)
            .and_then(|pad| pad.buttons.get(button))
            .and_then(|bar| bar.sensors.get(sensor))
            .copied()
        else {
            return false;
        };
        if matches!(targets[state.adv_sel], AdvTarget::SensorRelease { .. }) {
            let Some((_, release)) = host::sensor_pair(state, dev, button, sv.firmware_index)
            else {
                return false;
            };
            host::adjust_release(
                state,
                dev,
                button,
                sensor,
                i32::from(sv.raw_value) - i32::from(release),
            );
        } else {
            let current = current_sensor_threshold(state, dev, button, sv.firmware_index)
                .unwrap_or(sv.raw_threshold);
            let delta = i32::from(sv.raw_value) - i32::from(current);
            adjust_sensor_threshold(state, dev, button, sensor, delta);
        }
        state.held = None;
        return true;
    }
    let Some(slot) = selected_slot(state) else {
        return false;
    };
    let Some(pad) = state.pads.get(slot.pad) else {
        return false;
    };
    let device = pad.device_id;
    let bar = &pad.buttons[slot.button];
    if pad.supports_advanced && bar.release_threshold.is_none() && !bar.sensors.is_empty() {
        // Per-sensor pad: each sensor to its own reading, so the panel trips
        // at exactly this load however it is spread across the sensors.
        let sensors: SmallVec<[(usize, u16, u16); 12]> = bar
            .sensors
            .iter()
            .map(|sv| (sv.firmware_index, sv.raw_threshold, sv.raw_value))
            .collect();
        for (fw, live, reading) in sensors {
            let current = current_sensor_threshold(state, device, slot.button, fw).unwrap_or(live);
            set_sensor_threshold(state, device, slot.button, fw, current, i32::from(reading));
        }
        state.held = None;
        return true;
    }
    let reading = i32::from(bar.aggregate_value);
    if let Some(live_release) = bar.release_threshold {
        let current = pending_threshold_pair(state, device, slot.button)
            .unwrap_or((bar.aggregate_threshold, live_release));
        // The first chord key already stepped (and may already have reached
        // hardware). Calibrate from the original pair so its partner drag is
        // undone, including when the reading equals the original threshold.
        let (press, release) = original_pair
            .filter(|p| p.device == device && p.button == slot.button && p.kind == slot.kind)
            .map_or(current, |p| (p.press, p.release));
        let focused = match slot.kind {
            ThresholdKind::Press => press,
            ThresholdKind::Release => release,
        };
        let next = step_threshold_pair(
            slot.kind,
            press,
            release,
            reading - i32::from(focused),
            threshold_gap(state),
            bar.min_raw_threshold,
            bar.max_raw_threshold,
        )
        .unwrap_or((press, release));
        if next != current {
            queue_unique(
                state,
                PadCommand::ThresholdPair {
                    device,
                    button: slot.button,
                    press: next.0,
                    release: next.1,
                },
            );
        }
    } else {
        let current =
            pending_simple_threshold(state, device, slot.button).unwrap_or(bar.aggregate_threshold);
        adjust_simple_threshold(state, reading - i32::from(current));
    }
    state.held = None;
    true
}

/// Keyboard `0` (main row or numpad) tares like the Up+Down chord, for
/// keyboard users who'd rather not chord. Returns whether the key was
/// consumed.
pub fn handle_raw_key_event(state: &mut State, key: &RawKeyboardEvent) -> bool {
    handle_raw_key_event_with_modifiers(state, key, false)
}

fn has_serial_pad(state: &State) -> bool {
    state
        .pads
        .iter()
        .any(|pad| pad.device_id.backend == BackendKind::Teejusb)
}

pub fn handle_raw_key_event_with_modifiers(
    state: &mut State,
    key: &RawKeyboardEvent,
    fine: bool,
) -> bool {
    if host::handle_key(state, key) {
        return true;
    }
    if state.fsr_enabled && has_serial_pad(state) && !state.profiles_mode && state.saving.is_none()
    {
        // Upstream Arduino firmware emits letter keys. Consume gameplay keys
        // before keymap translation, and use physical arrows for editor control.
        // Keyboard events do not carry a USB device ID, so virtual lane actions
        // alone cannot distinguish a pad from the user's keyboard.
        let action = match key.code {
            KeyCode::ArrowLeft => Some(VirtualAction::p1_menu_left),
            KeyCode::ArrowRight => Some(VirtualAction::p1_menu_right),
            KeyCode::ArrowUp => Some(VirtualAction::p1_menu_up),
            KeyCode::ArrowDown => Some(VirtualAction::p1_menu_down),
            _ => None,
        };
        if let Some(action) = action {
            if !key.pressed {
                note_release(state, action);
            } else if !key.repeat {
                apply_direction_press(state, ui_action(action).unwrap(), fine);
            }
            return true;
        }
        if !matches!(
            key.code,
            KeyCode::Enter
                | KeyCode::NumpadEnter
                | KeyCode::Escape
                | KeyCode::Tab
                | KeyCode::ShiftLeft
                | KeyCode::ShiftRight
                | KeyCode::Digit0
                | KeyCode::Numpad0
        ) {
            return true;
        }
    }
    state.fsr_enabled
        && key.pressed
        && !key.repeat
        && matches!(key.code, KeyCode::Digit0 | KeyCode::Numpad0)
        && tare_focused(state)
}

/// Whether saving is available for the cursor pad (set by the app each frame).
pub const fn set_save_available(state: &mut State, available: bool) {
    state.save_available = available;
}

/// Whether `DeadSync` is managing pad config (set by the app each frame). Drives the
/// "edits here are temporary" caption on the standalone Configure Pads screen.
pub const fn set_managed_active(state: &mut State, active: bool) {
    state.managed_active = active;
}

/// Open the "save this pad as a profile" name-entry box. No-op if there are no
/// pads, if already saving, or if the cursor pad can't be saved (not an
/// in-session SMX pad). Works in both the Simple and Advanced views.
pub fn begin_save(state: &mut State) {
    if !state.save_available || state.pads.is_empty() || state.saving.is_some() {
        return;
    }
    clear_hold(state);
    state.saving = Some(SaveDraft::default());
}

/// Replace the cursor pad's saved-config list (pushed by the app each frame).
pub fn set_profiles(state: &mut State, profiles: Vec<ProfileListEntry>) {
    state.profiles = profiles;
    let count = state.profiles.len() + 1; // +1 for the "save new" row
    if state.profiles_sel >= count {
        state.profiles_sel = count - 1;
    }
}

/// Open the "Profiles" management list over the current view. Same gating as
/// `begin_save` (in-session SMX pad).
pub const fn begin_profiles(state: &mut State) {
    if !state.save_available || state.pads.is_empty() || state.saving.is_some() {
        return;
    }
    clear_hold(state);
    state.profiles_mode = true;
    state.profiles_sel = 0;
    state.delete_armed = false;
}

/// Clear any transient modal state (profiles list / save box). Called when the
/// overlay is (re)opened so it always lands on the Simple view.
pub fn reset_modes(state: &mut State) {
    state.profiles_mode = false;
    state.saving = None;
    state.delete_armed = false;
    state.profiles_sel = 0;
    // The press/release lock returns to ON each time the editor is entered,
    // like the official tool; "at your own risk" mode is opt-in per session.
    state.threshold_lock_off = false;
    clear_hold(state);
}

pub const fn is_profiles_mode(state: &State) -> bool {
    state.profiles_mode
}

/// The saved-config entry under the profiles-list cursor (`None` on the "save
/// new" row at index 0).
fn profile_at_cursor(state: &State) -> Option<&ProfileListEntry> {
    if state.profiles_sel == 0 {
        return None;
    }
    state.profiles.get(state.profiles_sel - 1)
}

/// Name of the saved config under the profiles-list cursor, for the app to act
/// on (apply / set default / delete). `None` on the "save new" row.
pub fn selected_profile_name(state: &State) -> Option<String> {
    profile_at_cursor(state).map(|e| e.name.clone())
}

/// Open the rename box for the config under the profiles-list cursor, pre-filled
/// with its current name. No-op on the "save new" row.
pub fn begin_rename(state: &mut State) {
    if state.saving.is_some() {
        return;
    }
    let Some(entry) = profile_at_cursor(state) else {
        return;
    };
    state.saving = Some(SaveDraft {
        name: entry.name.clone(),
        set_default: entry.is_default,
        rename_of: Some(entry.name.clone()),
    });
    clear_hold(state);
}

/// Handle a Delete press in the profiles list: the first arms a confirm, the
/// second (returns `true`) tells the caller to actually delete the cursor config.
pub fn delete_key(state: &mut State) -> bool {
    if !state.profiles_mode || profile_at_cursor(state).is_none() {
        return false;
    }
    if state.delete_armed {
        state.delete_armed = false;
        true
    } else {
        state.delete_armed = true;
        false
    }
}

/// Edit handling while the Profiles management list is open. Navigation + apply
/// (Start) + set-default (Select); rename / delete arrive via raw keys. Back
/// disarms a pending delete, else closes the list.
fn apply_profiles_edit(state: &mut State, ev: &InputEvent) -> EditResult {
    if is_back(ev.action) {
        clear_hold(state);
        if state.delete_armed {
            state.delete_armed = false;
        } else {
            state.profiles_mode = false;
        }
        return EditResult::Handled;
    }
    if let Some(ui) = ui_action(ev.action) {
        profiles_nav(state, ui);
        begin_hold(state, ui, false);
    }
    if state.profiles_sel == 0 {
        // "Save current as new" — Start or Select opens the name box.
        if is_start(ev.action) || is_select(ev.action) {
            begin_save(state);
        }
        return EditResult::Handled;
    }
    if is_start(ev.action) {
        return EditResult::ApplyProfile;
    }
    if is_select(ev.action) {
        return EditResult::SetDefaultProfile;
    }
    EditResult::Handled
}

/// Move the profiles-list cursor (Up/Left = previous, Down/Right = next).
fn profiles_nav(state: &mut State, ui: UiAction) {
    let count = state.profiles.len() + 1; // row 0 = "save current as new"
    match ui {
        UiAction::Raise | UiAction::PrevBar => {
            state.profiles_sel = (state.profiles_sel + count - 1) % count;
        }
        UiAction::Lower | UiAction::NextBar => {
            state.profiles_sel = (state.profiles_sel + 1) % count;
        }
    }
    state.delete_armed = false;
}

pub const fn is_saving(state: &State) -> bool {
    state.saving.is_some()
}

/// Toggle the name box's "Set as default" flag (driven by Up/Down on the
/// keyboard, which the raw-key path otherwise swallows for text entry).
pub const fn toggle_save_default(state: &mut State) {
    if let Some(d) = state.saving.as_mut() {
        d.set_default = !d.set_default;
    }
}

/// Whether the save box currently has a non-blank name (ready to confirm).
pub fn save_name_nonempty(state: &State) -> bool {
    state
        .saving
        .as_ref()
        .is_some_and(|d| !d.name.trim().is_empty())
}

/// Take the confirmed save draft, clearing save mode.
pub const fn take_save(state: &mut State) -> Option<SaveDraft> {
    state.saving.take()
}

/// Feed a raw key into the name-entry box. `backspace` removes the last char;
/// otherwise printable characters from `text` are appended. Returns whether
/// save mode is active (i.e. the event was consumed by the name box).
pub fn save_key_input(state: &mut State, backspace: bool, text: Option<&str>) -> bool {
    let Some(draft) = state.saving.as_mut() else {
        return false;
    };
    if backspace {
        draft.name.pop();
    } else if let Some(text) = text {
        for c in text.chars() {
            if (c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
                && draft.name.chars().count() < MAX_PROFILE_NAME_LEN
            {
                draft.name.push(c);
            }
        }
    }
    true
}

/// The pad device the cursor is currently on — the Advanced pad if open,
/// otherwise the Simple-view cursor's pad.
pub fn selected_device(state: &State) -> Option<PadDeviceId> {
    if let Some(dev) = state.advanced {
        return Some(dev);
    }
    selected_slot(state)
        .and_then(|s| state.pads.get(s.pad))
        .map(|p| p.device_id)
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy,
        },
    );
    push_content(actors, state, false);
}

pub fn get_actors(state: &State) -> Vec<Actor> {
    let mut actors = Vec::new();
    push_actors(
        &mut actors,
        state,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    actors
}

/// Render the title, pads/messages, and instructions without a background.
/// `as_overlay` adjusts z-order and the footer hints for the Song Select overlay.
pub fn push_content(actors: &mut Vec<Actor>, state: &State, as_overlay: bool) {
    actors.reserve(160);
    let theme = theme(state.active_color_index);
    // As an overlay we draw above Song Select; as a screen we start near 0.
    let zb = if as_overlay { 1450.0 } else { 0.0 };

    let advanced_pad = state.advanced.and_then(|dev| pad_index(state, dev));
    let title = if advanced_pad.is_some() {
        "CONFIGURE PADS  -  ADVANCED"
    } else {
        "CONFIGURE PADS"
    };
    actors.push(act!(text:
        font("miso"):
        settext(crate::i18n::tr_ui(&title)):
        align(0.5, 0.0):
        xy(screen_center_x(), 36.0):
        zoom(1.2):
        horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.95):
        z(20.0 + zb)
    ));

    if !state.fsr_enabled {
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "Disabled")):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y() - 16.0):
            zoom(1.0):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.9):
            z(20.0 + zb)
        ));
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "EnableHint")):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y() + 14.0):
            zoom(0.7):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.8):
            z(20.0 + zb)
        ));
        push_footer(
            actors,
            Footer::Simple {
                as_overlay,
                advanced_available: false,
                save_available: false,
                threshold_lock: None,
            },
            zb,
        );
        return;
    }

    if state.pads.is_empty() {
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "NoPads")):
            align(0.5, 0.5):
            xy(screen_center_x(), screen_center_y()):
            zoom(1.0):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.85):
            z(20.0 + zb)
        ));
        push_footer(
            actors,
            Footer::Simple {
                as_overlay,
                advanced_available: false,
                save_available: false,
                threshold_lock: None,
            },
            zb,
        );
        return;
    }

    // While DeadSync manages pad config, direct edits on the standalone screen are
    // transient (re-applied on launch / profile / pad change). Caption the screen to
    // send the user to the persistent path. The Song Select overlay has its own
    // save/profile flow (`!as_overlay`); the Advanced view's top area is too packed
    // to fit this without clipping the pad name, and you always reach Advanced from
    // the simple view anyway, so only caption the simple view (`advanced_pad.is_none()`).
    if !as_overlay
        && state.managed_active
        && advanced_pad.is_none()
        && selected_device(state).is_some_and(|device| device.backend == BackendKind::Smx)
    {
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "TemporaryEdits")):
            align(0.5, 0.0):
            xy(screen_center_x(), 58.0):
            zoom(0.66):
            horizalign(center):
            diffuse(CAUTION_TEXT[0], CAUTION_TEXT[1], CAUTION_TEXT[2], CAUTION_TEXT[3]):
            z(20.0 + zb)
        ));
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "SaveProfilesHint")):
            align(0.5, 0.0):
            xy(screen_center_x(), 76.0):
            zoom(0.62):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.8):
            z(20.0 + zb)
        ));
    }

    if state.profiles_mode {
        build_profiles(actors, state, &theme, zb);
    } else if let Some(pad_idx) = advanced_pad {
        build_advanced(actors, state, pad_idx, &theme, zb);
    } else {
        build_simple(actors, state, &theme, as_overlay, zb);
    }
    if let Some(draft) = &state.saving {
        push_save_box(actors, state, draft, zb);
    }
    host::push_controls(actors, state, zb);
}

pub fn build_content(state: &State, as_overlay: bool) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(160);
    push_content(&mut actors, state, as_overlay);
    actors
}

/// The "Profiles" management list: the cursor pad's saved configs with Apply /
/// Set default / Rename / Delete actions.
fn build_profiles(actors: &mut Vec<Actor>, state: &State, theme: &Theme, zb: f32) {
    let cx = screen_center_x();
    let pad_name = selected_device(state)
        .and_then(|dev| state.pads.iter().find(|p| p.device_id == dev))
        .map_or("", |p| p.device_name.as_ref());
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr_fmt("PadConfig", "ProfilesTitle", &[("pad_name", pad_name)])): align(0.5, 0.0):
        xy(cx, 84.0): zoom(0.95): horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.95): z(20.0 + zb)
    ));

    let row_h = 34.0;
    let rows = state.profiles.len() + 1;
    let top = (rows as f32 * row_h).mul_add(-0.5, screen_center_y()) - 8.0;
    for row in 0..rows {
        let y = (row as f32).mul_add(row_h, top);
        let selected = state.profiles_sel == row;
        if selected {
            // push_quad is top-anchored; center it on the row's text baseline (y).
            let qh = row_h - 6.0;
            push_quad(
                actors,
                cx,
                y - qh * 0.5,
                540.0,
                qh,
                with_alpha(theme.frame, 0.30),
                9.0 + zb,
            );
        }
        let (label, color) = if row == 0 {
            (crate::i18n::tr("PadConfig", "SaveNew").to_string(), ON_TEXT)
        } else {
            let e = &state.profiles[row - 1];
            // `* ` marks the active (applied) config; `(default)` is independent
            // so a config that is both reads e.g. "* Soft   (default)".
            let mut label = String::new();
            if e.is_active {
                label.push_str("* ");
            }
            label.push_str(&e.name);
            if e.is_default {
                label.push_str(&crate::i18n::tr("PadConfig", "DefaultTag"));
            }
            // The active config is tinted even when the cursor is elsewhere.
            let color = if selected {
                SELECTED_TEXT
            } else if e.is_active {
                ON_TEXT
            } else {
                [1.0, 1.0, 1.0, 0.9]
            };
            (label, color)
        };
        actors.push(act!(text:
            font("miso"): settext(label): align(0.5, 0.5):
            xy(cx, y): zoom(0.85): horizalign(center):
            diffuse(color[0], color[1], color[2], color[3]): z(12.0 + zb)
        ));
    }

    // Footer hints (vary with the cursor row + delete-arm state).
    let bottom = screen_height();
    let line = |actors: &mut Vec<Actor>, text: String, y: f32, color: [f32; 4]| {
        actors.push(act!(text:
            font("miso"): settext(text): align(0.5, 0.5):
            xy(cx, y): zoom(0.7): horizalign(center):
            diffuse(color[0], color[1], color[2], color[3]): z(20.0 + zb)
        ));
    };
    line(
        actors,
        crate::i18n::tr("PadConfig", "SelectHint").to_string(),
        bottom - 94.0,
        [1.0, 1.0, 1.0, 0.85],
    );
    if state.profiles_sel == 0 {
        line(
            actors,
            crate::i18n::tr("PadConfig", "NameSaveHint").to_string(),
            bottom - 70.0,
            [1.0, 1.0, 1.0, 0.85],
        );
    } else if state.delete_armed {
        // One line: orange warning + a normal-colored &BACK; glyph. A glyph
        // inherits its actor's diffuse, so split into two actors that meet at the
        // center — orange text right-anchored, gray "&BACK; to cancel" left-anchored.
        let y = bottom - 70.0;
        actors.push(act!(text:
            font("miso"): settext(crate::i18n::tr("PadConfig", "ConfirmDeleteHint")):
            align(1.0, 0.5): xy(cx, y): zoom(0.7): horizalign(right):
            diffuse(CAUTION_TEXT[0], CAUTION_TEXT[1], CAUTION_TEXT[2], CAUTION_TEXT[3]):
            z(20.0 + zb)
        ));
        actors.push(act!(text:
            font("miso"): settext(crate::i18n::tr("PadConfig", "CancelHint")):
            align(0.0, 0.5): xy(cx, y): zoom(0.7): horizalign(left):
            diffuse(1.0, 1.0, 1.0, 0.85): z(20.0 + zb)
        ));
    } else {
        line(
            actors,
            crate::i18n::tr("PadConfig", "ActivateHint").to_string(),
            bottom - 70.0,
            [1.0, 1.0, 1.0, 0.85],
        );
        line(
            actors,
            crate::i18n::tr("PadConfig", "ProfileActionsHint").to_string(),
            bottom - 46.0,
            [1.0, 1.0, 1.0, 0.85],
        );
    }
    line(
        actors,
        crate::i18n::tr("PadConfig", "ReturnHint").to_string(),
        bottom - 22.0,
        [1.0, 1.0, 1.0, 0.85],
    );
}

/// Modal name-entry box drawn over the Simple view while saving a pad profile.
fn push_save_box(actors: &mut Vec<Actor>, state: &State, draft: &SaveDraft, zb: f32) {
    let cx = screen_center_x();
    let cy = screen_center_y();
    // High z so it sits above everything (overlay base z is ~1450).
    let z = 60.0 + zb;
    // Dim + panel.
    push_quad(
        actors,
        cx,
        cy - 90.0,
        520.0,
        180.0,
        [0.0, 0.0, 0.0, 0.92],
        z,
    );
    let pad_name = selected_device(state)
        .and_then(|dev| state.pads.iter().find(|p| p.device_id == dev))
        .map_or("", |p| p.device_name.as_ref());
    let title = if draft.rename_of.is_some() {
        crate::i18n::tr("PadConfig", "RenameTitle").to_string()
    } else {
        crate::i18n::tr_fmt("PadConfig", "SaveTitle", &[("pad_name", pad_name)]).to_string()
    };
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr_ui(&title)): align(0.5, 0.5):
        xy(cx, cy - 64.0): zoom(0.85): horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.95): z(z + 1.0)
    ));
    // Name with a blinking-ish caret (static underscore is fine).
    let shown = if draft.name.is_empty() {
        "_".to_owned()
    } else {
        format!("{}_", draft.name)
    };
    actors.push(act!(text:
        font("miso"): settext(shown): align(0.5, 0.5):
        xy(cx, cy - 30.0): zoom(1.0): horizalign(center):
        diffuse(SELECTED_TEXT[0], SELECTED_TEXT[1], SELECTED_TEXT[2], SELECTED_TEXT[3]): z(z + 1.0)
    ));
    let (def_label, def_color) = if draft.set_default {
        (crate::i18n::tr("PadConfig", "DefaultOn"), ON_TEXT)
    } else {
        (crate::i18n::tr("PadConfig", "DefaultOff"), OFF_TEXT)
    };
    actors.push(act!(text:
        font("miso"): settext(def_label): align(0.5, 0.5):
        xy(cx, cy): zoom(0.7): horizalign(center):
        diffuse(def_color[0], def_color[1], def_color[2], def_color[3]): z(z + 1.0)
    ));
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr("PadConfig", "ToggleDefaultHint")): align(0.5, 0.5):
        xy(cx, cy + 28.0): zoom(0.62): horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.8): z(z + 1.0)
    ));
    actors.push(act!(text:
        font("miso"): settext(crate::i18n::tr("PadConfig", "SaveCancelHint")): align(0.5, 0.5):
        xy(cx, cy + 50.0): zoom(0.62): horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.8): z(z + 1.0)
    ));
}

// ─── Simple view ─────────────────────────────────────────────────────────────

fn button_label_text(label: ButtonLabel) -> TextContent {
    match label {
        ButtonLabel::Named(name) => TextContent::Static(name),
        ButtonLabel::Hid(number) => TextContent::inline_format(format_args!("Button {number}"))
            .expect("a u8 HID button label fits inline text"),
        ButtonLabel::Sensor(number) => {
            TextContent::inline_format(format_args!("Sensor {number}")).unwrap()
        }
        ButtonLabel::Group(number) => {
            TextContent::inline_format(format_args!("Group {number}")).unwrap()
        }
    }
}

fn simple_group_width(buttons: usize, bar_w: f32, gap: f32) -> f32 {
    if buttons == 0 {
        return 0.0;
    }
    gap.mul_add(buttons.saturating_sub(1) as f32, bar_w * buttons as f32)
}

fn build_simple(actors: &mut Vec<Actor>, state: &State, theme: &Theme, as_overlay: bool, zb: f32) {
    let selected_cursor = selected_slot(state);
    let (visible, page, pages) = paging::simple_page(state);
    paging::push_page_indicator(actors, page, pages, 76.0, zb);
    let natural_panel_widths: SmallVec<[f32; 4]> = visible
        .iter()
        .map(|(_, range)| {
            PANEL_PAD_X.mul_add(2.0, simple_group_width(range.len(), BAR_WIDTH, BAR_GAP))
        })
        .collect();
    let natural_w = PAD_GAP.mul_add(
        visible.len().saturating_sub(1) as f32,
        natural_panel_widths.iter().sum::<f32>(),
    );
    let scale = (SCREEN_PAD_X.mul_add(-2.0, screen_width()) / natural_w.max(1.0)).min(1.0);
    let bar_w = BAR_WIDTH * scale;
    let bar_gap = BAR_GAP * scale;
    let pad_gap = PAD_GAP * scale;
    let panel_pad = PANEL_PAD_X * scale;
    let label_zoom = scale.clamp(0.45, 1.0);
    let panel_widths: SmallVec<[f32; 4]> = visible
        .iter()
        .map(|(_, range)| simple_group_width(range.len(), bar_w, bar_gap) + panel_pad * 2.0)
        .collect();
    let total_w =
        panel_widths.iter().sum::<f32>() + pad_gap * visible.len().saturating_sub(1) as f32;
    let panel_h = BAR_HEIGHT + 140.0;
    // Nudge up so the 4-line footer ("...Select Panel") never clips the boxes.
    let top_y = screen_center_y() - panel_h * 0.5 - 14.0;
    let mut panel_left = screen_center_x() - total_w * 0.5;

    for (visible_index, (pad_idx, range)) in visible.iter().enumerate() {
        let pad_idx = *pad_idx;
        let pad = &state.pads[pad_idx];
        let panel_w = panel_widths[visible_index];
        let panel_cx = panel_w.mul_add(0.5, panel_left);
        push_frame(
            actors,
            panel_cx,
            top_y,
            panel_w,
            panel_h,
            theme.frame,
            10.0 + zb,
        );
        actors.push(act!(text:
            font("miso"):
            settext(pad.device_name.clone()):
            align(0.5, 0.0):
            xy(panel_cx, top_y + 14.0):
            zoom(0.82):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.9):
            z(12.0 + zb)
        ));

        if selected_cursor.is_some_and(|slot| slot.pad == pad_idx) {
            paging::push_status(actors, pad, screen_center_x(), screen_height() - 117.0, zb);
        }

        let track_y = top_y + 84.0;
        let group_w = simple_group_width(range.len(), bar_w, bar_gap);
        let left = panel_cx - group_w * 0.5 + bar_w * 0.5;
        for (visible_button, btn_idx) in range.clone().enumerate() {
            let button = &pad.buttons[btn_idx];
            let x = (visible_button as f32).mul_add(bar_w + bar_gap, left);
            // The focused threshold of this button, if the cursor is on it
            // (dual-threshold buttons hold two cursor stops).
            let focused_kind = selected_cursor
                .filter(|s| s.pad == pad_idx && s.button == btn_idx)
                .map(|s| s.kind);
            let selected = focused_kind.is_some();
            let curve = button.value_curve;
            if let Some(live_release) = button.release_threshold {
                // Load cells: four corner readings (numbered) sharing the
                // panel's press/release threshold pair (pending edits are
                // queued as a pair, so both values come from one lookup).
                let (press, release) = pending_threshold_pair(state, pad.device_id, btn_idx)
                    .unwrap_or((button.aggregate_threshold, live_release));
                push_value_cluster(
                    actors,
                    x,
                    track_y,
                    bar_w,
                    label_zoom,
                    button_label_text(button.label),
                    &button.sensors,
                    ClusterThresholds {
                        press_label: TextContent::inline_u16(press),
                        press_norm: curve.normalize(press),
                        release: Some((TextContent::inline_u16(release), curve.normalize(release))),
                        focused: focused_kind,
                        lock_off: state.threshold_lock_off,
                    },
                    button.active,
                    theme,
                    11.0 + zb,
                );
                continue;
            }
            // Single-threshold buttons: a pending whole-button edit shows one
            // value; otherwise show the live per-sensor range ("200-230") so
            // Advanced edits are visible here, with faded ghost lines at the
            // divergent per-sensor thresholds.
            let mut ghost_norms = SmallVec::<[f32; 4]>::new();
            let (threshold_label, threshold_norm) =
                if let Some(v) = pending_simple_threshold(state, pad.device_id, btn_idx) {
                    (TextContent::inline_u16(v), curve.normalize(v))
                } else {
                    let (mn, mx) = sensor_threshold_range(button);
                    let label = if mn == mx {
                        TextContent::inline_u16(mx)
                    } else {
                        ghost_norms = divergent_sensor_threshold_norms(button);
                        threshold_text(mn, mx)
                    };
                    (label, curve.normalize(mx))
                };
            if pad.simple_per_sensor_bars {
                // Per-sensor bars without a separate release threshold.
                push_value_cluster(
                    actors,
                    x,
                    track_y,
                    bar_w,
                    label_zoom,
                    button_label_text(button.label),
                    &button.sensors,
                    ClusterThresholds {
                        press_label: threshold_label,
                        press_norm: threshold_norm,
                        release: None,
                        focused: focused_kind,
                        lock_off: state.threshold_lock_off,
                    },
                    button.active,
                    theme,
                    11.0 + zb,
                );
            } else {
                // A panel with every sensor disabled in Advanced reads as off.
                let disabled =
                    !button.sensors.is_empty() && button.sensors.iter().all(|s| !s.enabled);
                push_bar(
                    actors,
                    button_label_text(button.label),
                    bar_w,
                    label_zoom,
                    button.aggregate_value,
                    curve.normalize(button.aggregate_value),
                    threshold_label,
                    threshold_norm,
                    &ghost_norms,
                    button.active,
                    disabled,
                    x,
                    track_y,
                    theme,
                    selected,
                    11.0 + zb,
                );
            }
        }
        panel_left += panel_w + pad_gap;
    }

    let selected_pad = selected_cursor.and_then(|s| state.pads.get(s.pad));
    let advanced_available = selected_pad.is_some_and(|p| p.supports_advanced);
    // Cursor on a load-cell pad: Start toggles the press/release lock instead.
    let threshold_lock = selected_pad
        .filter(|p| !p.supports_advanced && pad_has_release(p))
        .map(|_| !state.threshold_lock_off);
    push_footer(
        actors,
        Footer::Simple {
            as_overlay,
            advanced_available,
            save_available: state.save_available,
            threshold_lock,
        },
        zb,
    );
}

// ─── Advanced view ───────────────────────────────────────────────────────────

fn build_advanced(actors: &mut Vec<Actor>, state: &State, pad_idx: usize, theme: &Theme, zb: f32) {
    let pad = &state.pads[pad_idx];
    let device = pad.device_id;
    let targets = advanced_targets(state);
    let focused = targets.get(state.adv_sel).copied();
    let (visible, page, pages) =
        paging::advanced_page(pad, focused, screen_width() - SCREEN_PAD_X * 2.0);
    paging::push_page_indicator(actors, page, pages, 88.0, zb);
    paging::push_status(actors, pad, screen_center_x(), screen_height() - 117.0, zb);

    actors.push(act!(text:
        font("miso"):
        settext(pad.device_name.clone()):
        align(0.5, 0.0):
        xy(screen_center_x(), 66.0):
        zoom(0.9):
        horizalign(center):
        diffuse(1.0, 1.0, 1.0, 0.92):
        z(20.0 + zb)
    ));

    // Total width across the (variable-width) button groups.
    let group_widths: SmallVec<[f32; 16]> = visible
        .iter()
        .map(|(_, range)| group_width(range.len()))
        .collect();
    let gaps = visible.len().saturating_sub(1);
    let bars_w = group_widths.iter().sum::<f32>();
    let group_gap = if gaps == 0 {
        0.0
    } else {
        ADV_GROUP_GAP
            .min(((SCREEN_PAD_X.mul_add(-2.0, screen_width()) - bars_w) / gaps as f32).max(8.0))
    };
    let total_w = bars_w + group_gap * gaps as f32;
    let mut group_left = screen_center_x() - total_w * 0.5;
    let top_y = ADV_TOP_Y;

    for (visible_index, (btn_idx, range)) in visible.iter().enumerate() {
        let btn_idx = *btn_idx;
        let button = &pad.buttons[btn_idx];
        let gw = group_widths[visible_index];
        let group_cx = gw.mul_add(0.5, group_left);
        // Button label above its sensor group.
        actors.push(act!(text:
            font("miso"):
            settext(button_label_text(button.label)):
            align(0.5, 1.0):
            xy(group_cx, top_y - 22.0):
            zoom(0.95):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.95):
            z(22.0 + zb)
        ));

        for (visible_sensor, s) in range.clone().enumerate() {
            let sensor = &button.sensors[s];
            let x = (visible_sensor as f32)
                .mul_add(ADV_BAR_W + ADV_BAR_GAP, ADV_BAR_W.mul_add(0.5, group_left));
            let fw = sensor.firmware_index;
            let pending = current_sensor_threshold(state, device, btn_idx, fw);
            let (threshold, threshold_norm) =
                sensor_threshold_view(sensor, button.value_curve, pending);
            let enabled = current_sensor_enabled(state, device, btn_idx, fw, sensor.enabled);
            let is_focused = matches!(focused, Some(AdvTarget::Sensor { button, sensor } | AdvTarget::SensorRelease { button, sensor }) if button==btn_idx && sensor==s);
            let bar_label = sensor.label.map_or_else(
                || sensor_index_text(sensor.firmware_index),
                TextContent::Static,
            );
            push_sensor_bar(
                actors,
                x,
                top_y,
                bar_label,
                sensor.raw_value,
                sensor.value_norm,
                sensor.active && enabled,
                threshold,
                threshold_norm,
                enabled,
                pad.supports_sensor_toggle,
                is_focused,
                theme,
                23.0 + zb,
            );
            host::push_release_line(
                actors,
                state,
                device,
                btn_idx,
                sensor,
                x,
                top_y,
                button.value_curve,
                focused
                    == Some(AdvTarget::SensorRelease {
                        button: btn_idx,
                        sensor: s,
                    }),
                zb,
            );
        }
        group_left += gw + group_gap;
    }

    // Extra Advanced section (pad-level), anchored just above the footer so it
    // doesn't leave a big gap under the sensor grid.
    let mut ey = screen_height() - 150.0;
    if pad.auto_recalibration.is_some() || pad.debounce_micros.is_some() {
        actors.push(act!(text:
            font("miso"):
            settext(crate::i18n::tr("PadConfig", "AdvancedWarning")):
            align(0.5, 0.5):
            xy(screen_center_x(), ey):
            zoom(0.62):
            horizalign(center):
            diffuse(CAUTION_TEXT[0], CAUTION_TEXT[1], CAUTION_TEXT[2], CAUTION_TEXT[3]):
            z(22.0 + zb)
        ));
        ey += 26.0;
    }
    if pad.auto_recalibration.is_some() {
        let on = current_auto_recal(state, device, pad.auto_recalibration.unwrap_or(true));
        let focused_here = focused == Some(AdvTarget::AutoRecal);
        push_setting_row(
            actors,
            crate::i18n::tr("PadConfig", "AutoRecalibration"),
            TextContent::Shared(crate::i18n::tr("Common", if on { "On" } else { "Off" })),
            on,
            focused_here,
            ey,
            zb,
        );
        ey += 24.0;
    }
    if pad.debounce_micros.is_some() {
        let us = current_debounce(
            state,
            device,
            pad.debounce_micros.unwrap_or(DEBOUNCE_DEFAULT_US),
        );
        let focused_here = focused == Some(AdvTarget::Debounce);
        push_setting_row(
            actors,
            crate::i18n::tr("PadConfig", "DebounceLabel"),
            format_ms_text(us),
            true,
            focused_here,
            ey,
            zb,
        );
    }

    push_footer(
        actors,
        Footer::Advanced {
            supports_toggle: pad.supports_sensor_toggle,
            save_available: state.save_available,
        },
        zb,
    );
}

fn sensor_threshold_view(
    sensor: &SensorView,
    curve: ValueCurve,
    pending: Option<u16>,
) -> (u16, f32) {
    pending.map_or((sensor.raw_threshold, sensor.threshold_norm), |value| {
        (value, curve.normalize(value))
    })
}

#[allow(clippy::too_many_arguments)]
fn push_sensor_bar(
    actors: &mut Vec<Actor>,
    x: f32,
    y: f32,
    sensor_label: TextContent,
    raw_value: u16,
    value_norm: f32,
    active: bool,
    raw_threshold: u16,
    threshold_norm: f32,
    enabled: bool,
    supports_toggle: bool,
    selected: bool,
    theme: &Theme,
    z: f32,
) {
    let value_norm = value_norm.clamp(0.0, 1.0);
    let threshold_norm = threshold_norm.clamp(0.0, 1.0);

    push_quad(actors, x, y, ADV_BAR_W, ADV_BAR_HEIGHT, TRACK_COLOR, z);

    let fill_h = value_norm * ADV_BAR_HEIGHT;
    if fill_h > 0.0 {
        let mut fill = if active { ACTIVE_FILL } else { theme.fill_idle };
        if !enabled {
            fill[3] *= 0.35; // dim a disabled sensor's fill
        }
        push_quad(
            actors,
            x,
            y + ADV_BAR_HEIGHT - fill_h,
            ADV_BAR_W,
            fill_h,
            fill,
            z + 1.0,
        );
    }

    let threshold_h = 2.0_f32;
    let threshold_y = threshold_h.mul_add(-0.5, (1.0 - threshold_norm).mul_add(ADV_BAR_HEIGHT, y));
    push_quad(
        actors,
        x,
        threshold_y,
        ADV_BAR_W,
        threshold_h,
        THRESHOLD_COLOR,
        z + 2.0,
    );

    if selected {
        let ox = x - f32::midpoint(ADV_BAR_W, 8.0);
        let oy = y - 16.0;
        let ow = ADV_BAR_W + 8.0;
        let oh = ADV_BAR_HEIGHT + 44.0;
        let t = 2.0_f32;
        let o = [1.0, 1.0, 1.0, 1.0];
        push_quad(actors, x, oy, ow, t, o, z + 2.5);
        push_quad(actors, x, oy + oh - t, ow, t, o, z + 2.5);
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox, oy): zoomto(t, oh): diffuse(o[0], o[1], o[2], o[3]): z(z + 2.5)
        ));
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox + ow - t, oy): zoomto(t, oh): diffuse(o[0], o[1], o[2], o[3]): z(z + 2.5)
        ));
    }

    let text_color = if selected {
        SELECTED_TEXT
    } else {
        [1.0, 1.0, 1.0, 0.95]
    };
    // Current pressure value above the bar (the threshold sits by its line).
    actors.push(act!(text:
        font("miso"): settext(TextContent::inline_u16(raw_value)): align(0.5, 1.0):
        xy(x, y - 2.0): zoom(0.5): horizalign(center):
        diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
    ));
    // Threshold value next to its line, like the Simple view; flip it below
    // the line near the top of the bar so it can't collide with the pressure.
    let (v_align, label_y) = if threshold_norm > 0.85 {
        (0.0, threshold_y + threshold_h + 1.0)
    } else {
        (1.0, threshold_y - 1.0)
    };
    actors.push(act!(text:
        font("miso"): settext(TextContent::inline_u16(raw_threshold)): align(0.5, v_align):
        xy(x, label_y): zoom(0.45): horizalign(center):
        diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
    ));
    // Sensor identifier (edge label, or 1-based number) directly below the bar.
    actors.push(act!(text:
        font("miso"): settext(sensor_label): align(0.5, 0.0):
        xy(x, y + ADV_BAR_HEIGHT + 4.0): zoom(0.5): horizalign(center):
        diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
    ));
    // Enable indicator under the identifier (only where the backend supports it).
    if supports_toggle {
        let (label, c) = if enabled {
            ("ON", ON_TEXT)
        } else {
            ("off", OFF_TEXT)
        };
        actors.push(act!(text:
            font("miso"): settext(label): align(0.5, 0.0):
            xy(x, y + ADV_BAR_HEIGHT + 17.0): zoom(0.46): horizalign(center):
            diffuse(c[0], c[1], c[2], c[3]): z(z + 3.0)
        ));
    }
}

fn push_setting_row(
    actors: &mut Vec<Actor>,
    label: impl Into<TextContent>,
    value: TextContent,
    value_on: bool,
    selected: bool,
    y: f32,
    zb: f32,
) {
    let label: TextContent = label.into();
    let cx = screen_center_x();
    let label_color = if selected {
        SELECTED_TEXT
    } else {
        [1.0, 1.0, 1.0, 0.92]
    };
    actors.push(act!(text:
        font("miso"): settext(label): align(1.0, 0.5):
        xy(cx - 8.0, y): zoom(0.75): horizalign(right):
        diffuse(label_color[0], label_color[1], label_color[2], label_color[3]): z(22.0 + zb)
    ));
    let vc = if !value_on {
        OFF_TEXT
    } else if selected {
        SELECTED_TEXT
    } else {
        ON_TEXT
    };
    actors.push(act!(text:
        font("miso"): settext(value): align(0.0, 0.5):
        xy(cx + 8.0, y): zoom(0.75): horizalign(left):
        diffuse(vc[0], vc[1], vc[2], vc[3]): z(22.0 + zb)
    ));
}

// ─── Edit logic ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UiAction {
    PrevBar,
    NextBar,
    Raise,
    Lower,
}

/// One focusable item in the Advanced view, traversed by Left/Right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AdvTarget {
    Sensor { button: usize, sensor: usize },
    SensorRelease { button: usize, sensor: usize },
    AutoRecal,
    Debounce,
}

fn enter_advanced(state: &mut State) {
    let Some(slot) = selected_slot(state) else {
        return;
    };
    if let Some(pad) = state.pads.get(slot.pad) {
        // Load-cell pads are Simple-only.
        if !pad.supports_advanced {
            return;
        }
        state.advanced = Some(pad.device_id);
        state.adv_sel = 0;
        clear_hold(state);
    }
}

/// Build the Advanced focus list (column-major: a button's sensors, then the
/// next button, then the pad-level Extra Advanced controls).
fn advanced_targets(state: &State) -> SmallVec<[AdvTarget; 18]> {
    let Some(dev) = state.advanced else {
        return SmallVec::new();
    };
    let Some(idx) = pad_index(state, dev) else {
        return SmallVec::new();
    };
    let pad = &state.pads[idx];
    let mut targets = SmallVec::new();
    for (b, button) in pad.buttons.iter().enumerate() {
        for s in 0..button.sensors.len() {
            targets.push(AdvTarget::Sensor {
                button: b,
                sensor: s,
            });
            if button.sensors[s].release_threshold.is_some() {
                targets.push(AdvTarget::SensorRelease {
                    button: b,
                    sensor: s,
                });
            }
        }
    }
    if pad.auto_recalibration.is_some() {
        targets.push(AdvTarget::AutoRecal);
    }
    if pad.debounce_micros.is_some() {
        targets.push(AdvTarget::Debounce);
    }
    targets
}

/// Start in the Advanced view: toggle the focused sensor / control.
fn toggle_advanced_focused(state: &mut State, dev: PadDeviceId) {
    let targets = advanced_targets(state);
    if targets.is_empty() {
        return;
    }
    if state.adv_sel >= targets.len() {
        state.adv_sel = targets.len() - 1;
    }
    toggle_focused(state, dev, targets[state.adv_sel]);
}

fn perform_advanced_ui_action(state: &mut State, dev: PadDeviceId, ui: UiAction, fine: bool) {
    let targets = advanced_targets(state);
    if targets.is_empty() {
        return;
    }
    if state.adv_sel >= targets.len() {
        state.adv_sel = targets.len() - 1;
    }
    match ui {
        UiAction::PrevBar => {
            state.adv_sel = (state.adv_sel + targets.len() - 1) % targets.len();
        }
        UiAction::NextBar => {
            state.adv_sel = (state.adv_sel + 1) % targets.len();
        }
        UiAction::Raise => edit_focused(state, dev, targets[state.adv_sel], true, fine),
        UiAction::Lower => edit_focused(state, dev, targets[state.adv_sel], false, fine),
    }
}

fn edit_focused(state: &mut State, dev: PadDeviceId, target: AdvTarget, up: bool, fine: bool) {
    match target {
        AdvTarget::SensorRelease { button, sensor } => {
            let step = if fine { 1 } else { i32::from(THRESHOLD_STEP) };
            host::adjust_release(state, dev, button, sensor, if up { step } else { -step });
        }
        AdvTarget::Sensor { button, sensor } => {
            let step = if fine { 1 } else { i32::from(THRESHOLD_STEP) };
            adjust_sensor_threshold(state, dev, button, sensor, if up { step } else { -step });
        }
        AdvTarget::AutoRecal => {
            queue_unique(
                state,
                PadCommand::AutoRecalibration {
                    device: dev,
                    enabled: up,
                },
            );
        }
        AdvTarget::Debounce => {
            let Some(pad) = pad_by_device(state, dev) else {
                return;
            };
            let live = pad.debounce_micros.unwrap_or(DEBOUNCE_DEFAULT_US);
            let current = current_debounce(state, dev, live);
            let step = i32::from(if fine {
                DEBOUNCE_FINE_US
            } else {
                DEBOUNCE_STEP_US
            });
            let next = (i32::from(current) + if up { step } else { -step })
                .clamp(i32::from(DEBOUNCE_MIN_US), i32::from(DEBOUNCE_MAX_US))
                as u16;
            if next != current {
                queue_unique(
                    state,
                    PadCommand::Debounce {
                        device: dev,
                        micros: next,
                    },
                );
            }
        }
    }
}

fn toggle_focused(state: &mut State, dev: PadDeviceId, target: AdvTarget) {
    match target {
        AdvTarget::SensorRelease { button, sensor } => {
            toggle_focused(state, dev, AdvTarget::Sensor { button, sensor });
        }
        AdvTarget::Sensor {
            button,
            sensor: disp,
        } => {
            let Some(pad) = pad_by_device(state, dev) else {
                return;
            };
            if !pad.supports_sensor_toggle {
                return;
            }
            let Some(sv) = pad.buttons.get(button).and_then(|b| b.sensors.get(disp)) else {
                return;
            };
            let fw = sv.firmware_index;
            let current = current_sensor_enabled(state, dev, button, fw, sv.enabled);
            queue_unique(
                state,
                PadCommand::SensorEnabled {
                    device: dev,
                    button,
                    sensor: fw,
                    enabled: !current,
                },
            );
        }
        AdvTarget::AutoRecal => {
            let Some(pad) = pad_by_device(state, dev) else {
                return;
            };
            let live = pad.auto_recalibration.unwrap_or(true);
            let current = current_auto_recal(state, dev, live);
            queue_unique(
                state,
                PadCommand::AutoRecalibration {
                    device: dev,
                    enabled: !current,
                },
            );
        }
        AdvTarget::Debounce => {}
    }
}

fn adjust_simple_threshold(state: &mut State, delta: i32) {
    let Some(slot) = selected_slot(state) else {
        return;
    };
    let Some(pad) = state.pads.get(slot.pad) else {
        return;
    };
    if !pad.thresholds_editable {
        return;
    }
    let button = slot.button;
    let bar = &pad.buttons[button];
    let device = pad.device_id;
    let (min, max) = (
        i32::from(bar.min_raw_threshold),
        i32::from(bar.max_raw_threshold),
    );

    let Some(live_release) = bar.release_threshold else {
        // Per-sensor pads: nudge every sensor by the step on its own, so
        // offsets tuned in Advanced survive a Simple-view adjustment.
        if pad.supports_advanced && !bar.sensors.is_empty() {
            let sensors: SmallVec<[(usize, u16); 12]> = bar
                .sensors
                .iter()
                .map(|sv| (sv.firmware_index, sv.raw_threshold))
                .collect();
            for (fw, live) in sensors {
                let current = current_sensor_threshold(state, device, button, fw).unwrap_or(live);
                set_sensor_threshold(
                    state,
                    device,
                    button,
                    fw,
                    current,
                    i32::from(current) + delta,
                );
            }
            return;
        }
        // Single-threshold button: the backend derives its own release side.
        let current =
            pending_simple_threshold(state, device, button).unwrap_or(bar.aggregate_threshold);
        let next = (i32::from(current) + delta).clamp(min, max) as u16;
        if next == current {
            return;
        }
        queue_unique(
            state,
            PadCommand::Threshold {
                device,
                button,
                sensor: None,
                value: next,
            },
        );
        return;
    };

    // Dual-threshold (load-cell) button: the pair is queued as one command so
    // it reaches the pad in a single write.
    let (pending_press, pending_release) = pending_threshold_pair(state, device, button)
        .unwrap_or((bar.aggregate_threshold, live_release));
    let Some((press, release)) = step_threshold_pair(
        slot.kind,
        pending_press,
        pending_release,
        delta,
        threshold_gap(state),
        bar.min_raw_threshold,
        bar.max_raw_threshold,
    ) else {
        return;
    };
    queue_unique(
        state,
        PadCommand::ThresholdPair {
            device,
            button,
            press,
            release,
        },
    );
}

/// Step one side of a press/release pair by `delta`: move the edited
/// threshold, dragging the partner along when they would end up closer than
/// `gap`, keeping both inside `min..=max`. `None` when the edited threshold
/// can't move, or when the clamps would move it against the requested
/// direction (possible if the stored pair starts closer together than the
/// gap).
fn step_threshold_pair(
    kind: ThresholdKind,
    press: u16,
    release: u16,
    delta: i32,
    gap: u16,
    min: u16,
    max: u16,
) -> Option<(u16, u16)> {
    let (press, release) = (i32::from(press), i32::from(release));
    let (gap, min, max) = (i32::from(gap), i32::from(min), i32::from(max));
    let (new_press, new_release) = match kind {
        ThresholdKind::Press => {
            let p = (press + delta).clamp(min + gap, max);
            (p, release.min(p - gap))
        }
        ThresholdKind::Release => {
            let r = (release + delta).clamp(min, max - gap);
            (press.max(r + gap), r)
        }
    };
    let (cur, new) = match kind {
        ThresholdKind::Press => (press, new_press),
        ThresholdKind::Release => (release, new_release),
    };
    if new == cur || (delta > 0) != (new > cur) {
        return None;
    }
    Some((new_press as u16, new_release as u16))
}

fn adjust_sensor_threshold(
    state: &mut State,
    dev: PadDeviceId,
    button: usize,
    disp: usize,
    delta: i32,
) {
    let Some(pad) = pad_by_device(state, dev) else {
        return;
    };
    if !pad.thresholds_editable {
        return;
    }
    let Some(bar) = pad.buttons.get(button) else {
        return;
    };
    let Some(sv) = bar.sensors.get(disp) else {
        return;
    };
    let fw = sv.firmware_index;
    let live = sv.raw_threshold;
    let current = current_sensor_threshold(state, dev, button, fw).unwrap_or(live);
    set_sensor_threshold(state, dev, button, fw, current, i32::from(current) + delta);
}

/// Queue one sensor's threshold, clamped to the button's editable range;
/// a no-op when it wouldn't change from `current`.
fn set_sensor_threshold(
    state: &mut State,
    dev: PadDeviceId,
    button: usize,
    fw: usize,
    current: u16,
    value: i32,
) {
    let Some(bar) = pad_by_device(state, dev).and_then(|p| p.buttons.get(button)) else {
        return;
    };
    let next = value.clamp(
        i32::from(bar.min_raw_threshold),
        i32::from(bar.max_raw_threshold),
    ) as u16;
    if next == current {
        return;
    }
    if let Some(release) = host::sensor_pair(state, dev, button, fw).map(|(_, release)| release) {
        let gap = current.saturating_sub(release).max(1);
        queue_unique(
            state,
            PadCommand::SensorThresholdPair {
                device: dev,
                button,
                sensor: fw,
                press: next,
                release: next.saturating_sub(gap),
            },
        );
        return;
    }
    queue_unique(
        state,
        PadCommand::Threshold {
            device: dev,
            button,
            sensor: Some(fw),
            value: next,
        },
    );
}

/// Replace any queued command of the same kind/target so a value can't pile up
/// multiple times in one frame, then push the new one.
fn queue_unique(state: &mut State, cmd: PadCommand) {
    state.pending.retain(|c| !same_target(c, &cmd));
    state.pending.push(cmd);
}

fn same_target(a: &PadCommand, b: &PadCommand) -> bool {
    use PadCommand::*;
    match (a, b) {
        (
            SensorThresholdPair {
                device: d1,
                button: b1,
                sensor: s1,
                ..
            },
            SensorThresholdPair {
                device: d2,
                button: b2,
                sensor: s2,
                ..
            },
        ) => d1 == d2 && b1 == b2 && s1 == s2,
        (
            HostControl {
                device: d1,
                action: a1,
            },
            HostControl {
                device: d2,
                action: a2,
            },
        ) => d1 == d2 && a1 == a2,
        (
            Threshold {
                device: d1,
                button: b1,
                sensor: s1,
                ..
            },
            Threshold {
                device: d2,
                button: b2,
                sensor: s2,
                ..
            },
        ) => d1 == d2 && b1 == b2 && s1 == s2,
        (
            ThresholdPair {
                device: d1,
                button: b1,
                ..
            },
            ThresholdPair {
                device: d2,
                button: b2,
                ..
            },
        ) => d1 == d2 && b1 == b2,
        (
            SensorEnabled {
                device: d1,
                button: b1,
                sensor: s1,
                ..
            },
            SensorEnabled {
                device: d2,
                button: b2,
                sensor: s2,
                ..
            },
        ) => d1 == d2 && b1 == b2 && s1 == s2,
        (AutoRecalibration { device: d1, .. }, AutoRecalibration { device: d2, .. }) => d1 == d2,
        (Debounce { device: d1, .. }, Debounce { device: d2, .. }) => d1 == d2,
        _ => false,
    }
}

// ─── Pending / live value lookups ──────────────────────────────────────────────

/// Most recently queued Simple-mode (whole-button) threshold for a pad+button.
fn pending_simple_threshold(state: &State, device: PadDeviceId, button: usize) -> Option<u16> {
    state.pending.iter().rev().find_map(|c| match *c {
        PadCommand::Threshold {
            device: d,
            button: b,
            sensor: None,
            value,
        } if d == device && b == button => Some(value),
        _ => None,
    })
}

/// Most recently queued press/release pair for a load-cell pad+button.
fn pending_threshold_pair(state: &State, device: PadDeviceId, button: usize) -> Option<(u16, u16)> {
    state.pending.iter().rev().find_map(|c| match *c {
        PadCommand::ThresholdPair {
            device: d,
            button: b,
            press,
            release,
        } if d == device && b == button => Some((press, release)),
        _ => None,
    })
}

/// Queued per-sensor threshold, if any.
fn current_sensor_threshold(
    state: &State,
    device: PadDeviceId,
    button: usize,
    sensor: usize,
) -> Option<u16> {
    state.pending.iter().rev().find_map(|c| match *c {
        PadCommand::SensorThresholdPair {
            device: d,
            button: b,
            sensor: s,
            press,
            ..
        } if d == device && b == button && s == sensor => Some(press),
        PadCommand::Threshold {
            device: d,
            button: b,
            sensor: Some(s),
            value,
        } if d == device && b == button && s == sensor => Some(value),
        _ => None,
    })
}

fn current_sensor_enabled(
    state: &State,
    device: PadDeviceId,
    button: usize,
    sensor: usize,
    live: bool,
) -> bool {
    state
        .pending
        .iter()
        .rev()
        .find_map(|c| match *c {
            PadCommand::SensorEnabled {
                device: d,
                button: b,
                sensor: s,
                enabled,
            } if d == device && b == button && s == sensor => Some(enabled),
            _ => None,
        })
        .unwrap_or(live)
}

fn current_auto_recal(state: &State, device: PadDeviceId, live: bool) -> bool {
    state
        .pending
        .iter()
        .rev()
        .find_map(|c| match *c {
            PadCommand::AutoRecalibration { device: d, enabled } if d == device => Some(enabled),
            _ => None,
        })
        .unwrap_or(live)
}

fn current_debounce(state: &State, device: PadDeviceId, live: u16) -> u16 {
    state
        .pending
        .iter()
        .rev()
        .find_map(|c| match *c {
            PadCommand::Debounce { device: d, micros } if d == device => Some(micros),
            _ => None,
        })
        .unwrap_or(live)
}

fn pad_index(state: &State, device: PadDeviceId) -> Option<usize> {
    state.pads.iter().position(|p| p.device_id == device)
}

fn pad_by_device(state: &State, device: PadDeviceId) -> Option<&PadView> {
    state.pads.iter().find(|p| p.device_id == device)
}

/// One Simple-view cursor stop: a button's single threshold, or one of the
/// release/press pair on a dual-threshold (load-cell) button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SimpleSlot {
    pad: usize,
    button: usize,
    kind: ThresholdKind,
}

/// How many Simple-view cursor stops a button holds: dual-threshold (load
/// cell) buttons get two, release (low) first then press (high), so stepping
/// right reads L-release, L-press, D-release, D-press, …
fn button_stops(button: &ButtonView) -> usize {
    1 + usize::from(button.release_threshold.is_some())
}

/// Resolve the flat cursor index to its stop without materializing the list.
fn selected_slot(state: &State) -> Option<SimpleSlot> {
    let mut rest = state.selected;
    for (p, pad) in state.pads.iter().enumerate() {
        for (b, button) in pad.buttons.iter().enumerate() {
            let stops = button_stops(button);
            if rest < stops {
                let kind = if stops == 2 && rest == 0 {
                    ThresholdKind::Release
                } else {
                    ThresholdKind::Press
                };
                return Some(SimpleSlot {
                    pad: p,
                    button: b,
                    kind,
                });
            }
            rest -= stops;
        }
    }
    None
}

/// Whether a pad has separately editable release thresholds (load cell).
fn pad_has_release(pad: &PadView) -> bool {
    pad.buttons.iter().any(|b| b.release_threshold.is_some())
}

/// The gap load-cell edits keep between release and press.
const fn threshold_gap(state: &State) -> u16 {
    if state.threshold_lock_off {
        UNLOCKED_THRESHOLD_GAP
    } else {
        LOCKED_THRESHOLD_GAP
    }
}

fn total_bars(state: &State) -> usize {
    state
        .pads
        .iter()
        .flat_map(|p| p.buttons.iter())
        .map(button_stops)
        .sum()
}

/// Min/max live threshold across a button's enabled sensors (for the
/// Simple-view range display); a disabled sensor's stale threshold never
/// fires, so it shouldn't widen the range. Buttons with no enabled sensors
/// report `(0, 0)` (the Simple bar shows OFF instead of a threshold).
fn sensor_threshold_range(button: &ButtonView) -> (u16, u16) {
    let mut mn = u16::MAX;
    let mut mx = 0u16;
    let mut any = false;
    for s in button.sensors.iter().filter(|s| s.enabled) {
        mn = mn.min(s.raw_threshold);
        mx = mx.max(s.raw_threshold);
        any = true;
    }
    if !any {
        return (0, 0);
    }
    (mn, mx)
}

/// Distinct enabled-sensor thresholds that diverge from a button's displayed
/// (max) threshold, for the Simple view's faded ghost lines after per-sensor
/// Advanced edits. Empty when every enabled sensor agrees.
fn divergent_sensor_threshold_norms(button: &ButtonView) -> SmallVec<[f32; 4]> {
    let (_, mx) = sensor_threshold_range(button);
    let mut thresholds = SmallVec::<[u16; 4]>::new();
    for s in button.sensors.iter().filter(|s| s.enabled) {
        if s.raw_threshold != mx && !thresholds.contains(&s.raw_threshold) {
            thresholds.push(s.raw_threshold);
        }
    }
    thresholds
        .into_iter()
        .map(|value| button.value_curve.normalize(value))
        .collect()
}

fn group_width(sensors: usize) -> f32 {
    if sensors == 0 {
        return ADV_BAR_W;
    }
    ((sensors - 1) as f32).mul_add(ADV_BAR_GAP, sensors as f32 * ADV_BAR_W)
}

fn format_ms_text(micros: u16) -> TextContent {
    TextContent::inline_format(format_args!("{:.1} ms", f32::from(micros) / 1000.0))
        .expect("a u16 microsecond value fits inline milliseconds text")
}

fn threshold_text(min: u16, max: u16) -> TextContent {
    if min == max {
        TextContent::inline_u16(max)
    } else {
        TextContent::inline_format(format_args!("{min}-{max}"))
            .expect("two u16 values and a separator fit inline text")
    }
}

fn sensor_index_text(index: usize) -> TextContent {
    TextContent::inline_format(format_args!("{}", index + 1))
        .expect("sensor index fits inline text")
}

// ─── Input mapping ─────────────────────────────────────────────────────────────

const fn ui_action(act: VirtualAction) -> Option<UiAction> {
    match act {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left => Some(UiAction::PrevBar),
        VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => Some(UiAction::NextBar),
        VirtualAction::p1_up
        | VirtualAction::p1_menu_up
        | VirtualAction::p2_up
        | VirtualAction::p2_menu_up => Some(UiAction::Raise),
        VirtualAction::p1_down
        | VirtualAction::p1_menu_down
        | VirtualAction::p2_down
        | VirtualAction::p2_menu_down => Some(UiAction::Lower),
        _ => None,
    }
}

const fn is_back(act: VirtualAction) -> bool {
    matches!(act, VirtualAction::p1_back | VirtualAction::p2_back)
}

const fn is_start(act: VirtualAction) -> bool {
    matches!(act, VirtualAction::p1_start | VirtualAction::p2_start)
}

const fn is_select(act: VirtualAction) -> bool {
    matches!(act, VirtualAction::p1_select | VirtualAction::p2_select)
}

const fn is_dedicated_menu_action(act: VirtualAction) -> bool {
    matches!(
        act,
        VirtualAction::p1_menu_up
            | VirtualAction::p1_menu_down
            | VirtualAction::p1_menu_left
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_menu_up
            | VirtualAction::p2_menu_down
            | VirtualAction::p2_menu_left
            | VirtualAction::p2_menu_right
    )
}

/// Controls allowed from a gamepad source (so a pad's menu buttons work but
/// stepping on its panels doesn't move the cursor).
const fn is_menu_control(act: VirtualAction) -> bool {
    is_dedicated_menu_action(act) || is_back(act) || is_start(act) || is_select(act)
}

// ─── Footer ──────────────────────────────────────────────────────────────────

enum Footer {
    Simple {
        as_overlay: bool,
        advanced_available: bool,
        save_available: bool,
        /// `Some(on)` when the cursor pad edits press/release pairs (load
        /// cell): Start toggles the 10-apart lock instead of Advanced.
        threshold_lock: Option<bool>,
    },
    Advanced {
        supports_toggle: bool,
        save_available: bool,
    },
}

fn push_footer(actors: &mut Vec<Actor>, footer: Footer, zb: f32) {
    let cx = screen_center_x();
    let bottom = screen_height();
    let line = |actors: &mut Vec<Actor>, text: std::sync::Arc<str>, y: f32| {
        actors.push(act!(text:
            font("miso"):
            settext(text):
            align(0.5, 0.5):
            xy(cx, y):
            zoom(0.7):
            horizalign(center):
            diffuse(1.0, 1.0, 1.0, 0.85):
            z(20.0 + zb)
        ));
    };
    match footer {
        Footer::Simple {
            as_overlay,
            advanced_available,
            save_available,
            threshold_lock,
        } => {
            line(
                actors,
                crate::i18n::tr("PadConfig", "SelectPanelHint"),
                bottom - 94.0,
            );
            // Kept static for the frame path; the regression test below binds
            // the embedded numbers to the edit constants.
            line(
                actors,
                crate::i18n::tr("PadConfig", "ThresholdHint"),
                bottom - 70.0,
            );
            // Combine the Start action (Advanced, or the press/release lock on
            // load-cell pads) + Save on one line; Save only when the cursor pad
            // has a profile to save to (in-session, local profile).
            let action_line = match (threshold_lock, advanced_available, save_available) {
                (Some(true), _, true) => Some(crate::i18n::tr("PadConfig", "LockOnProfilesHint")),
                (Some(false), _, true) => Some(crate::i18n::tr("PadConfig", "LockOffProfilesHint")),
                (Some(true), _, false) => Some(crate::i18n::tr("PadConfig", "LockOnHint")),
                (Some(false), _, false) => Some(crate::i18n::tr("PadConfig", "LockOffHint")),
                (None, true, true) => Some(crate::i18n::tr("PadConfig", "AdvancedProfilesHint")),
                (None, false, true) => Some(crate::i18n::tr("PadConfig", "ProfilesHint")),
                (None, true, false) => Some(crate::i18n::tr("PadConfig", "AdvancedHint")),
                (None, false, false) => None,
            };
            if let Some(action_line) = action_line {
                line(actors, action_line, bottom - 46.0);
            }
            let back = if as_overlay {
                crate::i18n::tr("PadConfig", "ReturnToMusicHint")
            } else {
                crate::i18n::tr("PadConfig", "ReturnToOptionsHint")
            };
            line(actors, back, bottom - 22.0);
        }
        Footer::Advanced {
            supports_toggle,
            save_available,
        } => {
            line(
                actors,
                crate::i18n::tr("PadConfig", "AdvancedThresholdHint"),
                bottom - 70.0,
            );
            let action_line = match (supports_toggle, save_available) {
                (true, true) => Some(crate::i18n::tr("PadConfig", "ToggleProfilesHint")),
                (true, false) => Some(crate::i18n::tr("PadConfig", "ToggleSensorHint")),
                (false, true) => Some(crate::i18n::tr("PadConfig", "ProfilesHint")),
                (false, false) => None,
            };
            if let Some(action_line) = action_line {
                line(actors, action_line, bottom - 46.0);
            }
            line(
                actors,
                crate::i18n::tr("PadConfig", "ReturnToSimpleHint"),
                bottom - 22.0,
            );
        }
    }
}

// ─── Shared drawing ────────────────────────────────────────────────────────────

const fn theme(active_color_index: i32) -> Theme {
    Theme {
        frame: with_alpha(color::decorative_rgba(active_color_index - 2), 0.95),
        fill_idle: with_alpha(color::decorative_rgba(active_color_index), 0.95),
    }
}

const fn with_alpha(mut rgba: [f32; 4], alpha: f32) -> [f32; 4] {
    rgba[3] = alpha;
    rgba
}

fn push_quad(actors: &mut Vec<Actor>, x: f32, y: f32, w: f32, h: f32, color: [f32; 4], z: f32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    actors.push(act!(quad:
        align(0.5, 0.0):
        xy(x, y):
        zoomto(w, h):
        diffuse(color[0], color[1], color[2], color[3]):
        z(z)
    ));
}

fn push_frame(
    actors: &mut Vec<Actor>,
    center_x: f32,
    top_y: f32,
    panel_w: f32,
    panel_h: f32,
    frame_color: [f32; 4],
    z: f32,
) {
    let left = panel_w.mul_add(-0.5, center_x);
    let right = panel_w.mul_add(0.5, center_x);
    push_quad(actors, center_x, top_y, panel_w, panel_h, PANEL_BG, z);
    push_quad(
        actors,
        center_x,
        top_y,
        panel_w,
        PANEL_BORDER_H,
        frame_color,
        z + 1.0,
    );
    push_quad(
        actors,
        center_x,
        top_y + panel_h - PANEL_BORDER_H,
        panel_w,
        PANEL_BORDER_H,
        frame_color,
        z + 1.0,
    );
    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(left, top_y):
        zoomto(PANEL_BORDER_H, panel_h):
        diffuse(frame_color[0], frame_color[1], frame_color[2], frame_color[3]):
        z(z + 1.0)
    ));
    actors.push(act!(quad:
        align(0.0, 0.0):
        xy(right - PANEL_BORDER_H, top_y):
        zoomto(PANEL_BORDER_H, panel_h):
        diffuse(frame_color[0], frame_color[1], frame_color[2], frame_color[3]):
        z(z + 1.0)
    ));
}

/// Threshold display inputs for one Simple-view value cluster: the press
/// (high) value and line position, the optional release (low) pair for
/// dual-threshold (load-cell) buttons, and the cursor/lock state that decides
/// which line is highlighted and in what color.
struct ClusterThresholds {
    press_label: TextContent,
    press_norm: f32,
    /// Release label + normalized line position (load-cell buttons only).
    release: Option<(TextContent, f32)>,
    /// Which of the pair the cursor is on, when this cluster is selected.
    focused: Option<ThresholdKind>,
    lock_off: bool,
}

/// Simple-view renderer for load-cell panels: draws each corner sensor as a
/// thin value bar (numbered 1-N) sharing one panel threshold line, inside the
/// same slot a single Simple bar would occupy.
#[allow(clippy::too_many_arguments)]
fn push_value_cluster(
    actors: &mut Vec<Actor>,
    x_center: f32,
    y: f32,
    slot_width: f32,
    label_zoom: f32,
    label: TextContent,
    sensors: &[SensorView],
    thresholds: ClusterThresholds,
    button_active: bool,
    theme: &Theme,
    z: f32,
) {
    let ClusterThresholds {
        press_label: threshold_label,
        press_norm: threshold_norm,
        release,
        focused: focused_kind,
        lock_off,
    } = thresholds;
    let selected = focused_kind.is_some();
    // With the press/release lock off, the selection highlight turns red to
    // read as an "at your own risk" state (dual-threshold clusters only).
    let sel = if lock_off && release.is_some() {
        LOCK_OFF_TEXT
    } else {
        SELECTED_TEXT
    };
    let threshold_norm = threshold_norm.clamp(0.0, 1.0);
    let n = sensors.len().max(1);
    let slot_scale = slot_width / BAR_WIDTH;
    let thin_w = 9.0 * slot_scale;
    let gap = 3.0 * slot_scale;
    let total = ((n - 1) as f32).mul_add(gap, n as f32 * thin_w);
    let start_left = x_center - total * 0.5;

    for (i, sensor) in sensors.iter().enumerate() {
        let bx = (i as f32).mul_add(thin_w + gap, start_left + thin_w * 0.5);
        push_quad(actors, bx, y, thin_w, BAR_HEIGHT, TRACK_COLOR, z);
        let vn = sensor.value_norm.clamp(0.0, 1.0);
        let fill_h = vn * BAR_HEIGHT;
        if fill_h > 0.0 {
            // All bars color from the PANEL state (the firmware's own
            // press/release hysteresis on real pads), not per sensor.
            let fill = if button_active {
                ACTIVE_FILL
            } else {
                theme.fill_idle
            };
            push_quad(
                actors,
                bx,
                y + BAR_HEIGHT - fill_h,
                thin_w,
                fill_h,
                fill,
                z + 1.0,
            );
        }
        // Sensor number (1-based) below its bar.
        let nc = if selected { sel } else { [1.0, 1.0, 1.0, 0.9] };
        actors.push(act!(text:
            font("miso"): settext(sensor_index_text(i)): align(0.5, 0.0):
            xy(bx, y + BAR_HEIGHT + 6.0): zoom(0.5): horizalign(center):
            diffuse(nc[0], nc[1], nc[2], nc[3]): z(z + 3.0)
        ));
    }

    // Press (high) threshold line across the whole cluster, plus a dimmer
    // release (low) line when the pad exposes one. The focused line of the
    // pair is highlighted and drawn on top.
    let press_focused = focused_kind == Some(ThresholdKind::Press);
    let release_focused = focused_kind == Some(ThresholdKind::Release);
    let threshold_h = 3.0_f32;
    let threshold_y = threshold_h.mul_add(-0.5, (1.0 - threshold_norm).mul_add(BAR_HEIGHT, y));
    let press_line = if press_focused { sel } else { THRESHOLD_COLOR };
    push_quad(
        actors,
        x_center,
        threshold_y,
        slot_width,
        threshold_h,
        press_line,
        z + if press_focused { 2.1 } else { 2.0 },
    );
    if let Some((_, release_norm)) = &release {
        let release_y = threshold_h.mul_add(
            -0.5,
            (1.0 - release_norm.clamp(0.0, 1.0)).mul_add(BAR_HEIGHT, y),
        );
        let release_line = if release_focused { sel } else { OFF_TEXT };
        push_quad(
            actors,
            x_center,
            release_y,
            slot_width,
            threshold_h,
            release_line,
            z + if release_focused { 2.1 } else { 2.0 },
        );
    }

    if selected {
        let ox = x_center - f32::midpoint(slot_width, 12.0 * slot_scale);
        let oy = y - 46.0;
        let ow = 12.0f32.mul_add(slot_scale, slot_width);
        let oh = BAR_HEIGHT + 82.0;
        let t = 2.0_f32;
        let o = [1.0, 1.0, 1.0, 1.0];
        push_quad(actors, x_center, oy, ow, t, o, z + 2.5);
        push_quad(actors, x_center, oy + oh - t, ow, t, o, z + 2.5);
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox, oy): zoomto(t, oh): diffuse(o[0], o[1], o[2], o[3]): z(z + 2.5)
        ));
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox + ow - t, oy): zoomto(t, oh): diffuse(o[0], o[1], o[2], o[3]): z(z + 2.5)
        ));
    }

    let text_color = if selected { sel } else { [1.0, 1.0, 1.0, 0.95] };
    // Current pressure (peak corner reading) above the bars, like the FSR
    // view; smaller, leaving room for the Press/Release caption above it.
    let peak = sensors.iter().map(|s| s.raw_value).max().unwrap_or(0);
    actors.push(act!(text:
        font("miso"): settext(TextContent::inline_u16(peak)): align(0.5, 1.0):
        xy(x_center, y - 6.0): zoom(0.68): horizalign(center):
        diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
    ));
    if let Some((release_label, _)) = release {
        // Release / press values side by side above the press line (low on the
        // left, like the official tool), each lit when it is the one focused.
        let plain = [1.0, 1.0, 1.0, 0.95];
        let rc = if release_focused { sel } else { plain };
        let pc = if press_focused { sel } else { plain };
        actors.push(act!(text:
            font("miso"): settext(release_label): align(1.0, 1.0):
            xy(x_center - 4.0, threshold_y - 3.0): zoom(0.68): horizalign(right):
            diffuse(rc[0], rc[1], rc[2], rc[3]): z(z + 3.0)
        ));
        actors.push(act!(text:
            font("miso"): settext(threshold_label): align(0.0, 1.0):
            xy(x_center + 4.0, threshold_y - 3.0): zoom(0.68): horizalign(left):
            diffuse(pc[0], pc[1], pc[2], pc[3]): z(z + 3.0)
        ));
        // Which of the pair the cursor is editing, above the pressure value.
        if let Some(kind) = focused_kind {
            let caption = match kind {
                ThresholdKind::Press => crate::i18n::tr("PadConfig", "PressThreshold"),
                ThresholdKind::Release => crate::i18n::tr("PadConfig", "ReleaseThreshold"),
            };
            actors.push(act!(text:
                font("miso"): settext(caption): align(0.5, 1.0):
                xy(x_center, y - 28.0): zoom(0.5): horizalign(center):
                diffuse(sel[0], sel[1], sel[2], sel[3]): z(z + 3.0)
            ));
        }
    } else {
        // Shared threshold value above the line.
        actors.push(act!(text:
            font("miso"): settext(threshold_label): align(0.5, 1.0):
            xy(x_center, threshold_y - 3.0): zoom(0.68): horizalign(center):
            diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
        ));
    }
    // Button label below the cluster.
    let label_color = if button_active {
        ACTIVE_FILL
    } else {
        text_color
    };
    actors.push(act!(text:
        font("miso"): settext(label): align(0.5, 0.0):
        xy(x_center, y + BAR_HEIGHT + 20.0): zoom(label_zoom): horizalign(center):
        diffuse(label_color[0], label_color[1], label_color[2], label_color[3]): z(z + 3.0)
    ));
}

#[allow(clippy::too_many_arguments)]
fn push_bar(
    actors: &mut Vec<Actor>,
    label: TextContent,
    slot_width: f32,
    label_zoom: f32,
    raw_value: u16,
    value_norm: f32,
    threshold_label: TextContent,
    threshold_norm: f32,
    ghost_norms: &[f32],
    active: bool,
    disabled: bool,
    x: f32,
    y: f32,
    theme: &Theme,
    selected: bool,
    z: f32,
) {
    let value_norm = value_norm.clamp(0.0, 1.0);
    let threshold_norm = threshold_norm.clamp(0.0, 1.0);
    let text_color = if selected {
        SELECTED_TEXT
    } else {
        [1.0, 1.0, 1.0, 0.95]
    };

    // Single muted track background.
    push_quad(actors, x, y, slot_width, BAR_HEIGHT, TRACK_COLOR, z);

    if selected {
        let slot_scale = slot_width / BAR_WIDTH;
        let ox = x - f32::midpoint(slot_width, 12.0 * slot_scale);
        let oy = y - 42.0;
        let ow = 12.0f32.mul_add(slot_scale, slot_width);
        let oh = BAR_HEIGHT + 78.0;
        let t = 2.0_f32;
        let outline = [1.0, 1.0, 1.0, 1.0];
        push_quad(actors, x, oy, ow, t, outline, z + 2.5);
        push_quad(actors, x, oy + oh - t, ow, t, outline, z + 2.5);
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox, oy): zoomto(t, oh):
            diffuse(outline[0], outline[1], outline[2], outline[3]): z(z + 2.5)
        ));
        actors.push(act!(quad:
            align(0.0, 0.0): xy(ox + ow - t, oy): zoomto(t, oh):
            diffuse(outline[0], outline[1], outline[2], outline[3]): z(z + 2.5)
        ));
    }

    // Whole panel disabled (every sensor turned off in Advanced): just say so.
    if disabled {
        let off = if selected {
            SELECTED_TEXT
        } else {
            CAUTION_TEXT
        };
        actors.push(act!(text:
            font("miso"): settext(crate::i18n::tr("Common", "Off")): align(0.5, 0.5):
            xy(x, BAR_HEIGHT.mul_add(0.5, y)): zoom(0.82): horizalign(center):
            diffuse(off[0], off[1], off[2], off[3]): z(z + 3.0)
        ));
        actors.push(act!(text:
            font("miso"): settext(label): align(0.5, 0.0):
            xy(x, y + BAR_HEIGHT + 8.0): zoom(label_zoom): horizalign(center):
            diffuse(0.6, 0.6, 0.65, 0.9): z(z + 3.0)
        ));
        return;
    }

    // Value fill rising from the bottom; turns green while the panel is
    // actually activated (real pad input state, which uses the firmware's
    // low/high hysteresis).
    let fill_h = value_norm * BAR_HEIGHT;
    if fill_h > 0.0 {
        let fill_color = if active { ACTIVE_FILL } else { theme.fill_idle };
        push_quad(
            actors,
            x,
            y + BAR_HEIGHT - fill_h,
            slot_width,
            fill_h,
            fill_color,
            z + 1.0,
        );
    }

    // Activation-threshold line.
    let threshold_h = 3.0_f32;
    let threshold_y = threshold_h.mul_add(-0.5, (1.0 - threshold_norm).mul_add(BAR_HEIGHT, y));
    push_quad(
        actors,
        x,
        threshold_y,
        slot_width,
        threshold_h,
        THRESHOLD_COLOR,
        z + 2.0,
    );
    // Faded ghost lines at per-sensor thresholds that diverge from the main
    // (max) line after Advanced edits, so the spread is visible from Simple.
    for gn in ghost_norms {
        let gy = (1.0 - gn.clamp(0.0, 1.0)).mul_add(BAR_HEIGHT, y) - 1.0;
        push_quad(
            actors,
            x,
            gy,
            slot_width,
            2.0,
            with_alpha(THRESHOLD_COLOR, 0.35),
            z + 1.9,
        );
    }

    // Current pressure value, kept high above the bar so a near-max threshold
    // number doesn't clip into it.
    actors.push(act!(text:
        font("miso"): settext(TextContent::inline_u16(raw_value)): align(0.5, 1.0):
        xy(x, y - 20.0): zoom(0.92): horizalign(center):
        diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
    ));
    // Threshold number sits above its line, except near the top where it would
    // collide with the pressure value — then drop it just below the line.
    if threshold_norm > 0.9 {
        actors.push(act!(text:
            font("miso"): settext(threshold_label): align(0.5, 0.0):
            xy(x, threshold_y + threshold_h + 2.0): zoom(0.68): horizalign(center):
            diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
        ));
    } else {
        actors.push(act!(text:
            font("miso"): settext(threshold_label): align(0.5, 1.0):
            xy(x, threshold_y - 3.0): zoom(0.68): horizalign(center):
            diffuse(text_color[0], text_color[1], text_color[2], text_color[3]): z(z + 3.0)
        ));
    }
    let label_color = if active { ACTIVE_FILL } else { text_color };
    actors.push(act!(text:
        font("miso"): settext(label): align(0.5, 0.0):
        xy(x, y + BAR_HEIGHT + 8.0): zoom(label_zoom): horizalign(center):
        diffuse(label_color[0], label_color[1], label_color[2], label_color[3]): z(z + 3.0)
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    // ── Event + pad fixtures ──

    fn ev(action: VirtualAction) -> InputEvent {
        ev_from(action, InputSource::Keyboard, true)
    }

    fn ev_from(action: VirtualAction, source: InputSource, pressed: bool) -> InputEvent {
        let now = Instant::now();
        InputEvent {
            action,
            input_slot: 0,
            pressed,
            source,
            timestamp: now,
            timestamp_host_nanos: 0,
            stored_at: now,
            emitted_at: now,
        }
    }

    pub(super) fn mk_sensor(fw: usize, threshold: u16) -> SensorView {
        SensorView {
            release_threshold: None,
            baseline: None,
            firmware_index: fw,
            label: None,
            raw_value: 0,
            value_norm: 0.0,
            raw_threshold: threshold,
            threshold_norm: ValueCurve::linear(250).normalize(threshold),
            active: false,
            enabled: true,
        }
    }

    fn mk_button(label: &'static str, threshold: u16) -> ButtonView {
        ButtonView {
            label: ButtonLabel::Named(label),
            sensors: [
                mk_sensor(0, threshold),
                mk_sensor(1, threshold),
                mk_sensor(2, threshold),
                mk_sensor(3, threshold),
            ]
            .into_iter()
            .collect(),
            min_raw_threshold: 5,
            max_raw_threshold: 250,
            aggregate_value: 0,
            aggregate_threshold: threshold,
            active: false,
            value_curve: ValueCurve::linear(250),
            release_threshold: None,
        }
    }

    /// A load-cell button: separate press/release thresholds over 20-200.
    fn mk_loadcell_button(label: &'static str, press: u16, release: u16) -> ButtonView {
        ButtonView {
            label: ButtonLabel::Named(label),
            sensors: [
                mk_sensor(0, press),
                mk_sensor(1, press),
                mk_sensor(2, press),
                mk_sensor(3, press),
            ]
            .into_iter()
            .collect(),
            min_raw_threshold: 20,
            max_raw_threshold: 200,
            aggregate_value: 0,
            aggregate_threshold: press,
            active: false,
            value_curve: ValueCurve::linear(250),
            release_threshold: Some(release),
        }
    }

    /// A 4-sensor-per-panel FSR-style SMX pad (Advanced + per-sensor toggle).
    fn smx_pad(index: usize, is_p2_side: bool) -> PadView {
        PadView {
            host_controls: None,
            device_id: PadDeviceId {
                backend: BackendKind::Smx,
                index,
            },
            device_name: format!("SMX {index}").into(),
            thresholds_editable: true,
            status: None,
            is_p2_side,
            buttons: [
                mk_button("L", 30),
                mk_button("D", 30),
                mk_button("U", 30),
                mk_button("R", 30),
            ]
            .into_iter()
            .collect(),
            supports_advanced: true,
            simple_per_sensor_bars: false,
            supports_sensor_toggle: true,
            auto_recalibration: Some(true),
            debounce_micros: Some(4000),
        }
    }

    /// A Simple-only (load-cell) pad: no Advanced view, and every button has a
    /// press/release pair (80/70, the lock's gap apart, like the Low preset).
    fn load_cell_pad(index: usize) -> PadView {
        let mut p = smx_pad(index, false);
        p.buttons = [
            mk_loadcell_button("L", 80, 70),
            mk_loadcell_button("D", 80, 70),
            mk_loadcell_button("U", 80, 70),
            mk_loadcell_button("R", 80, 70),
        ]
        .into_iter()
        .collect();
        p.supports_advanced = false;
        p.simple_per_sensor_bars = true;
        p.supports_sensor_toggle = false;
        p.auto_recalibration = None;
        p.debounce_micros = None;
        p
    }

    pub(super) fn fsrio_pad(buttons: &[u8]) -> PadView {
        PadView {
            host_controls: None,
            device_id: PadDeviceId {
                backend: BackendKind::Fsrio,
                index: 0,
            },
            device_name: "FSRIO".into(),
            thresholds_editable: true,
            status: None,
            is_p2_side: false,
            buttons: buttons
                .iter()
                .enumerate()
                .map(|(sensor, &button)| {
                    let mut view = mk_button("", 30);
                    view.label = ButtonLabel::Hid(button);
                    view.sensors.clear();
                    view.sensors.push(mk_sensor(sensor, 30));
                    view
                })
                .collect(),
            supports_advanced: true,
            simple_per_sensor_bars: false,
            supports_sensor_toggle: false,
            auto_recalibration: None,
            debounce_micros: None,
        }
    }

    fn with_pad() -> State {
        let mut s = init();
        set_pads(&mut s, vec![smx_pad(0, false)]);
        s
    }

    fn serial_pad(count: usize) -> PadView {
        let mut pad = fsrio_pad(&[]);
        pad.device_id.backend = BackendKind::Teejusb;
        pad.device_name = "Serial FSR".into();
        pad.buttons = (0..count)
            .map(|index| {
                let mut button = mk_button("", 500);
                button.label = ButtonLabel::Sensor((index + 1) as u16);
                button.sensors = [mk_sensor(index, 500)].into_iter().collect();
                button.min_raw_threshold = 0;
                button.max_raw_threshold = 1023;
                button.value_curve = ValueCurve::linear(1023);
                button
            })
            .collect();
        pad
    }

    #[test]
    fn serial_keyboard_panels_cannot_operate_editor_but_physical_arrows_can() {
        let mut state = init();
        set_fsr_enabled(&mut state, true);
        set_filter(
            &mut state,
            PadFilter::Sides {
                p1: false,
                p2: true,
            },
        );
        set_pads(&mut state, vec![serial_pad(5)]);
        assert_eq!(state.pads.len(), 1); // serial devices have no player-side identity
        apply_edit(&mut state, &ev(VirtualAction::p1_up), false);
        assert!(take_commands(&mut state).is_empty());
        let key = |code, pressed| RawKeyboardEvent {
            code,
            pressed,
            repeat: false,
            timestamp: Instant::now(),
            host_nanos: 0,
        };
        assert!(handle_raw_key_event(&mut state, &key(KeyCode::KeyD, true)));
        assert!(take_commands(&mut state).is_empty());
        assert!(handle_raw_key_event_with_modifiers(
            &mut state,
            &key(KeyCode::ArrowUp, true),
            true
        ));
        let commands = take_commands(&mut state);
        assert!(matches!(
            commands.as_slice(),
            [PadCommand::Threshold {
                value: 501,
                sensor: Some(0),
                ..
            }]
        ));
        assert!(handle_raw_key_event(
            &mut state,
            &key(KeyCode::ArrowUp, false)
        ));
        assert!(state.held.is_none());
        assert!(!handle_raw_key_event(
            &mut state,
            &key(KeyCode::Escape, true)
        ));
    }

    #[test]
    fn unidentified_serial_firmware_is_visible_but_cannot_be_edited_or_tared() {
        let mut state = init();
        let mut pad = serial_pad(4);
        pad.thresholds_editable = false;
        pad.status = Some("Firmware not identified".into());
        set_pads(&mut state, vec![pad]);
        adjust_simple_threshold(&mut state, 5);
        assert!(!tare_focused(&mut state));
        enter_advanced(&mut state);
        let device = state.advanced.unwrap();
        adjust_sensor_threshold(&mut state, device, 0, 0, 5);
        assert!(take_commands(&mut state).is_empty());
    }

    #[test]
    fn serial_pages_keep_the_selected_sensor_visible_and_edits_address_firmware_index() {
        let mut state = init();
        set_pads(&mut state, vec![serial_pad(32)]);
        state.selected = 24;
        let (visible, page, pages) = paging::simple_page(&state);
        assert_eq!((page, pages), (3, 4));
        assert_eq!(visible.as_slice(), &[(0, 24..32)]);
        adjust_simple_threshold(&mut state, 5);
        assert!(matches!(
            take_commands(&mut state).as_slice(),
            [PadCommand::Threshold {
                sensor: Some(24),
                value: 505,
                ..
            }]
        ));
        // A single group larger than FSRio's former twelve-sensor capacity.
        state.pads[0].buttons[0].sensors = (0..64).map(|i| mk_sensor(i, 500)).collect();
        state.pads[0].buttons.truncate(1);
        for sensor in 0..64 {
            let focus = Some(AdvTarget::Sensor { button: 0, sensor });
            let (groups, _, pages) = paging::advanced_page(&state.pads[0], focus, 600.0);
            assert!(pages > 1);
            assert!(
                groups
                    .iter()
                    .any(|(button, range)| *button == 0 && range.contains(&sensor))
            );
            let width = groups
                .iter()
                .map(|(_, range)| group_width(range.len()))
                .sum::<f32>()
                + groups.len().saturating_sub(1) as f32 * ADV_GROUP_GAP;
            assert!(width <= 600.0);
        }
    }

    #[test]
    fn grouped_serial_simple_adjustments_preserve_individual_offsets() {
        let mut state = init();
        let mut pad = serial_pad(1);
        pad.buttons[0].sensors = [mk_sensor(9, 100), mk_sensor(2, 200)].into_iter().collect();
        set_pads(&mut state, vec![pad]);
        adjust_simple_threshold(&mut state, 5);
        let commands = take_commands(&mut state);
        assert!(matches!(
            commands[0],
            PadCommand::Threshold {
                sensor: Some(9),
                value: 105,
                ..
            }
        ));
        assert!(matches!(
            commands[1],
            PadCommand::Threshold {
                sensor: Some(2),
                value: 205,
                ..
            }
        ));
    }

    // ── Simple-view navigation + editing ──

    #[test]
    fn simple_nav_wraps_and_targets_the_cursor_button() {
        let mut s = with_pad();
        // Raise on the landing bar edits button 0 (a whole-button Simple edit).
        assert_eq!(
            apply_edit(&mut s, &ev(VirtualAction::p1_up), false),
            EditResult::Handled
        );
        let cmds = take_commands(&mut s);
        assert!(matches!(
            cmds[0],
            PadCommand::Threshold {
                button: 0,
                sensor: Some(_),
                ..
            }
        ));
        // NextBar advances the cursor button; the 4th press wraps back to 0.
        for expect in [1usize, 2, 3, 0] {
            apply_edit(&mut s, &ev(VirtualAction::p1_right), false);
            apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
            let cmds = take_commands(&mut s);
            assert!(matches!(cmds[0], PadCommand::Threshold { button, .. } if button == expect));
        }
    }

    #[test]
    fn dynamic_fsrio_buttons_share_simple_and_advanced_navigation() {
        let mut s = init();
        set_pads(&mut s, vec![fsrio_pad(&[1, 3, 5, 6, 9, 10, 12, 16])]);
        assert_eq!(total_bars(&s), 8);
        assert!(!build_content(&s, false).is_empty());
        assert_eq!(
            button_label_text(s.pads[0].buttons[7].label).as_str(),
            "Button 16"
        );

        for _ in 0..7 {
            apply_edit(&mut s, &ev(VirtualAction::p1_right), false);
        }
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        assert!(matches!(
            take_commands(&mut s)[0],
            PadCommand::Threshold { button: 7, .. }
        ));

        apply_edit(&mut s, &ev(VirtualAction::p1_start), false);
        assert_eq!(advanced_targets(&s).len(), 8);
        assert!(!build_content(&s, false).is_empty());
        assert_eq!(sensor_index_text(7).as_str(), "8");
    }

    #[test]
    fn prev_bar_wraps_to_last_bar() {
        let mut s = with_pad(); // 4 bars
        apply_edit(&mut s, &ev(VirtualAction::p1_left), false); // 0 -> 3
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        let cmds = take_commands(&mut s);
        assert!(matches!(cmds[0], PadCommand::Threshold { button: 3, .. }));
    }

    #[test]
    fn raise_lower_step_clamp_and_dedup() {
        let mut s = with_pad();
        // Two raises in one frame collapse to one queued command per sensor
        // (+5 each), never a pile-up.
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        let cmds = take_commands(&mut s);
        assert_eq!(cmds.len(), 4);
        assert!(
            cmds.iter()
                .all(|c| matches!(c, PadCommand::Threshold { value: 40, .. })) // 30 -> 40
        );
        // Lowering past the minimum clamps at min_raw_threshold (5).
        for _ in 0..20 {
            apply_edit(&mut s, &ev(VirtualAction::p1_down), false);
        }
        let cmds = take_commands(&mut s);
        assert_eq!(cmds.len(), 4);
        assert!(
            cmds.iter()
                .all(|c| matches!(c, PadCommand::Threshold { value: 5, .. }))
        );
    }

    #[test]
    fn fine_step_is_one() {
        let mut s = with_pad();
        apply_edit(&mut s, &ev(VirtualAction::p1_up), true); // fine = Shift held
        let cmds = take_commands(&mut s);
        assert!(matches!(cmds[0], PadCommand::Threshold { value: 31, .. })); // 30 -> 31
    }

    // ── Input source gating (stepping on a panel must not move the cursor) ──

    #[test]
    fn gamepad_panel_press_ignored_but_menu_control_allowed() {
        let mut s = with_pad();
        // A raw panel press (gamepad, non-menu action) is swallowed: no edit.
        let r = apply_edit(
            &mut s,
            &ev_from(VirtualAction::p1_up, InputSource::Gamepad, true),
            false,
        );
        assert_eq!(r, EditResult::Handled);
        assert!(take_commands(&mut s).is_empty());
        // A dedicated menu control from the same gamepad does edit (one
        // command per sensor of the cursor panel).
        apply_edit(
            &mut s,
            &ev_from(VirtualAction::p1_menu_up, InputSource::Gamepad, true),
            false,
        );
        assert_eq!(take_commands(&mut s).len(), 4);
    }

    #[test]
    fn release_events_are_noops() {
        let mut s = with_pad();
        let r = apply_edit(
            &mut s,
            &ev_from(VirtualAction::p1_up, InputSource::Keyboard, false),
            false,
        );
        assert_eq!(r, EditResult::Handled);
        assert!(take_commands(&mut s).is_empty());
    }

    #[test]
    fn p2_actions_also_drive_the_ui() {
        let mut s = with_pad();
        apply_edit(&mut s, &ev(VirtualAction::p2_up), false);
        assert_eq!(take_commands(&mut s).len(), 4);
    }

    // ── Back / exit ──

    #[test]
    fn back_at_simple_level_exits_to_parent() {
        let mut s = with_pad();
        assert_eq!(
            apply_edit(&mut s, &ev(VirtualAction::p1_back), false),
            EditResult::ExitToParent
        );
    }

    #[test]
    fn back_exits_even_with_no_pads_connected() {
        let mut s = init();
        assert_eq!(
            apply_edit(&mut s, &ev(VirtualAction::p1_back), false),
            EditResult::ExitToParent
        );
    }

    // ── Pad set / filtering / cursor tracking ──

    #[test]
    fn set_pads_filters_by_side() {
        for (p1, p2, index) in [(true, false, 0), (false, true, 1)] {
            let mut s = init();
            set_filter(&mut s, PadFilter::Sides { p1, p2 });
            set_pads(
                &mut s,
                vec![smx_pad(0, false), smx_pad(1, true), fsrio_pad(&[1, 3])],
            );
            assert_eq!(total_bars(&s), FIXTURE_BUTTON_COUNT + 2);
            assert_eq!(selected_device(&s).map(|d| d.index), Some(index));
            assert_eq!(s.pads.len(), 2);
            assert_eq!(s.pads[0].device_id.backend, BackendKind::Smx);
            assert_eq!(s.pads[1].device_id.backend, BackendKind::Fsrio);
        }
    }

    #[test]
    fn fsrio_thresholds_are_editable_for_either_player_side() {
        for (p1, p2, action) in [
            (true, false, VirtualAction::p1_up),
            (false, true, VirtualAction::p2_up),
        ] {
            let mut s = init();
            set_filter(&mut s, PadFilter::Sides { p1, p2 });
            let pad = fsrio_pad(&[1, 3]);
            let device = pad.device_id;
            set_pads(&mut s, vec![pad]);

            assert_eq!(selected_device(&s), Some(device));
            assert_eq!(total_bars(&s), 2);
            apply_edit(&mut s, &ev(action), false);
            assert_eq!(
                take_commands(&mut s),
                vec![PadCommand::Threshold {
                    device,
                    button: 0,
                    sensor: Some(0),
                    value: 35,
                }]
            );
        }
    }

    #[test]
    fn live_snapshot_storage_survives_take_refill_and_filter() {
        let mut state = init();
        let mut pads = Vec::with_capacity(4);
        pads.extend([smx_pad(0, false), smx_pad(1, true)]);
        let storage = pads.as_ptr();
        set_pads(&mut state, pads);

        let mut pads = take_pads(&mut state);
        assert_eq!(pads.as_ptr(), storage);
        pads.clear();
        pads.extend([smx_pad(0, false), smx_pad(1, true)]);
        set_filter(
            &mut state,
            PadFilter::Sides {
                p1: false,
                p2: true,
            },
        );
        set_pads(&mut state, pads);

        let pads = take_pads(&mut state);
        assert_eq!(pads.as_ptr(), storage);
        assert_eq!(pads.len(), 1);
        assert!(pads[0].is_p2_side);
    }

    #[test]
    fn selected_device_follows_cursor_across_pads() {
        let mut s = init();
        set_pads(&mut s, vec![smx_pad(0, false), smx_pad(1, true)]);
        assert_eq!(selected_device(&s).map(|d| d.index), Some(0));
        for _ in 0..FIXTURE_BUTTON_COUNT {
            apply_edit(&mut s, &ev(VirtualAction::p1_right), false); // step onto pad 1
        }
        assert_eq!(selected_device(&s).map(|d| d.index), Some(1));
    }

    #[test]
    fn set_pads_clamps_cursor_when_pads_shrink() {
        let mut s = init();
        set_pads(&mut s, vec![smx_pad(0, false), smx_pad(1, true)]); // 8 bars
        for _ in 0..7 {
            apply_edit(&mut s, &ev(VirtualAction::p1_right), false); // cursor at last bar
        }
        set_pads(&mut s, vec![smx_pad(0, false)]); // now 4 bars; cursor must clamp
        assert_eq!(selected_device(&s).map(|d| d.index), Some(0));
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        assert!(matches!(
            take_commands(&mut s)[0],
            PadCommand::Threshold { button: 3, .. }
        ));
    }

    // ── Advanced view ──

    #[test]
    fn advanced_edits_one_sensor_then_toggles_auto_recal() {
        let mut s = with_pad();
        // Start drills into Advanced; Raise edits the focused sensor's own threshold.
        apply_edit(&mut s, &ev(VirtualAction::p1_start), false);
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        let cmds = take_commands(&mut s);
        assert!(matches!(
            cmds[0],
            PadCommand::Threshold {
                button: 0,
                sensor: Some(0),
                value: 35,
                ..
            }
        ));
        // Step past the 16 sensors to the AutoRecal target; Start toggles it off.
        for _ in 0..(FIXTURE_BUTTON_COUNT * 4) {
            apply_edit(&mut s, &ev(VirtualAction::p1_right), false);
        }
        apply_edit(&mut s, &ev(VirtualAction::p1_start), false);
        assert!(matches!(
            take_commands(&mut s).last().unwrap(),
            PadCommand::AutoRecalibration { enabled: false, .. }
        ));
    }

    #[test]
    fn start_does_not_enter_advanced_on_simple_only_pad() {
        let mut s = init();
        set_pads(&mut s, vec![load_cell_pad(0)]);
        // On a load-cell pad Start toggles the press/release lock, not Advanced.
        apply_edit(&mut s, &ev(VirtualAction::p1_start), false);
        assert!(s.advanced.is_none());
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        // Still Simple → a whole-button pair edit, not a per-sensor one.
        assert!(matches!(
            take_commands(&mut s)[0],
            PadCommand::ThresholdPair { .. }
        ));
    }

    // ── Load-cell press/release pairs ──

    #[test]
    fn load_cell_buttons_step_release_then_press() {
        let mut s = init();
        set_pads(&mut s, vec![load_cell_pad(0)]);
        assert_eq!(total_bars(&s), 2 * FIXTURE_BUTTON_COUNT);
        // The landing slot is L's release (low) threshold: raising it (with
        // the lock on, 80/70) drags press along in the same pair command…
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        assert!(matches!(
            take_commands(&mut s)[0],
            PadCommand::ThresholdPair {
                button: 0,
                press: 85,
                release: 75,
                ..
            }
        ));
        // …one step right is L's press (high), which raises alone…
        apply_edit(&mut s, &ev(VirtualAction::p1_right), false);
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        assert!(matches!(
            take_commands(&mut s)[0],
            PadCommand::ThresholdPair {
                button: 0,
                press: 85,
                release: 70,
                ..
            }
        ));
        // …and the next is D's release.
        apply_edit(&mut s, &ev(VirtualAction::p1_right), false);
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        assert!(matches!(
            take_commands(&mut s)[0],
            PadCommand::ThresholdPair {
                button: 1,
                press: 85,
                release: 75,
                ..
            }
        ));
    }

    #[test]
    fn divergent_sensor_thresholds_lists_distinct_enabled_non_max_values() {
        let mut b = mk_button("L", 50);
        // Uniform sensors: nothing diverges, no ghost lines.
        assert!(divergent_sensor_threshold_norms(&b).is_empty());
        b.sensors[0].raw_threshold = 30;
        b.sensors[1].raw_threshold = 40;
        b.sensors[2].raw_threshold = 40;
        // sensors[3] stays at 50: the max, drawn as the main line.
        assert_eq!(
            divergent_sensor_threshold_norms(&b).as_slice(),
            [
                ValueCurve::linear(250).normalize(30),
                ValueCurve::linear(250).normalize(40),
            ]
        );
        // A disabled sensor's stale threshold never fires, so it draws no
        // ghost line and stops widening the range label.
        b.sensors[0].enabled = false;
        assert_eq!(
            divergent_sensor_threshold_norms(&b).as_slice(),
            [ValueCurve::linear(250).normalize(40)]
        );
        assert_eq!(sensor_threshold_range(&b), (40, 50));
    }

    #[test]
    fn fsrio_threshold_uses_the_sensor_display_curve() {
        let curve = ValueCurve::quartic_blend(850, 0.9, 0.1);
        let sensor = SensorView {
            release_threshold: None,
            baseline: None,
            firmware_index: 0,
            label: None,
            raw_value: 195,
            value_norm: curve.normalize(195),
            raw_threshold: 120,
            threshold_norm: curve.normalize(120),
            active: true,
            enabled: true,
        };

        let (raw, threshold_norm) = sensor_threshold_view(&sensor, curve, None);
        assert_eq!(raw, 120);
        assert_eq!(threshold_norm, sensor.threshold_norm);
        assert!(sensor.value_norm > threshold_norm);
        assert_ne!(threshold_norm, ValueCurve::linear(850).normalize(raw));

        let (raw, threshold_norm) = sensor_threshold_view(&sensor, curve, Some(317));
        assert_eq!(raw, 317);
        assert_eq!(threshold_norm, curve.normalize(raw));
    }

    #[test]
    fn static_footer_numbers_match_edit_constants() {
        assert_eq!(
            "Up/Down - Threshold +/- 5 (Shift +/- 1)   Up+Down or 0 - Tare to live reading",
            format!(
                "Up/Down - Threshold +/- {THRESHOLD_STEP} (Shift +/- 1)   Up+Down or 0 - Tare to live reading"
            )
        );
        assert_eq!(
            "&START; Press/Release lock: ON (keeps them 10 apart)",
            crate::i18n::tr_fmt(
                "PadConfig",
                "LockOn",
                &[("gap", &LOCKED_THRESHOLD_GAP.to_string())]
            )
            .to_string()
        );
        assert_eq!(
            "&START; Press/Release lock: OFF (keeps them 10 apart)",
            crate::i18n::tr_fmt(
                "PadConfig",
                "LockOff",
                &[("gap", &LOCKED_THRESHOLD_GAP.to_string())]
            )
            .to_string()
        );
    }

    #[test]
    fn start_toggles_the_press_release_lock_on_load_cell_pads() {
        let mut s = init();
        set_pads(&mut s, vec![load_cell_pad(0)]);
        assert!(!s.threshold_lock_off);
        apply_edit(&mut s, &ev(VirtualAction::p1_start), false);
        assert!(s.threshold_lock_off);
        assert!(s.advanced.is_none());
        apply_edit(&mut s, &ev(VirtualAction::p1_start), false);
        assert!(!s.threshold_lock_off);
    }

    #[test]
    fn locked_release_raise_drags_press_along() {
        let mut s = init();
        set_pads(&mut s, vec![load_cell_pad(0)]); // 80/70: exactly the gap apart
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false); // release 70 -> 75
        let cmds = take_commands(&mut s);
        assert_eq!(cmds.len(), 1);
        assert!(matches!(
            cmds[0],
            PadCommand::ThresholdPair {
                press: 85,
                release: 75,
                ..
            }
        ));
    }

    #[test]
    fn locked_press_lower_drags_release_along() {
        let mut s = init();
        set_pads(&mut s, vec![load_cell_pad(0)]);
        apply_edit(&mut s, &ev(VirtualAction::p1_right), false); // onto L press
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false); // press 80 -> 75
        let cmds = take_commands(&mut s);
        assert_eq!(cmds.len(), 1);
        assert!(matches!(
            cmds[0],
            PadCommand::ThresholdPair {
                press: 75,
                release: 65,
                ..
            }
        ));
    }

    #[test]
    fn locked_press_raise_leaves_release_alone() {
        let mut s = init();
        set_pads(&mut s, vec![load_cell_pad(0)]);
        apply_edit(&mut s, &ev(VirtualAction::p1_right), false); // onto L press
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false); // press 80 -> 85, gap widens
        let cmds = take_commands(&mut s);
        assert_eq!(cmds.len(), 1);
        assert!(matches!(
            cmds[0],
            PadCommand::ThresholdPair {
                press: 85,
                release: 70,
                ..
            }
        ));
    }

    #[test]
    fn lock_off_still_keeps_release_below_press() {
        let mut s = init();
        set_pads(&mut s, vec![load_cell_pad(0)]);
        apply_edit(&mut s, &ev(VirtualAction::p1_start), false); // lock off
        apply_edit(&mut s, &ev(VirtualAction::p1_right), false); // onto L press
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false); // 80 -> 75: release untouched
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false); // 75 -> 70: release nudged to 69
        // Same-frame edits collapse into the latest pair.
        let cmds = take_commands(&mut s);
        assert_eq!(cmds.len(), 1);
        assert!(matches!(
            cmds[0],
            PadCommand::ThresholdPair {
                press: 70,
                release: 69,
                ..
            }
        ));
    }

    #[test]
    fn locked_lower_press_noops_when_pair_sits_under_the_gap() {
        let mut s = init();
        let mut pad = load_cell_pad(0);
        // A pair closer than the gap (possible after unlocked edits): lowering
        // press can't produce a legal pair, so it must not move anything.
        pad.buttons[0] = mk_loadcell_button("L", 25, 20);
        set_pads(&mut s, vec![pad]);
        apply_edit(&mut s, &ev(VirtualAction::p1_right), false); // onto L press
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false);
        assert!(take_commands(&mut s).is_empty());
    }

    #[test]
    fn step_threshold_pair_drags_clamps_and_noops() {
        use ThresholdKind::{Press, Release};
        let step = |kind, press, release, delta| {
            step_threshold_pair(kind, press, release, delta, 10, 20, 200)
        };
        // Raising release drags press along to keep the gap…
        assert_eq!(step(Release, 80, 70, 5), Some((85, 75)));
        // …raising press just widens the gap…
        assert_eq!(step(Press, 80, 70, 5), Some((85, 70)));
        // …and lowering press drags release.
        assert_eq!(step(Press, 80, 70, -5), Some((75, 65)));
        // Clamped at the top of the range, the partner still keeps the gap.
        assert_eq!(step(Release, 195, 185, 5), Some((200, 190)));
        // At the limit the edited threshold can't move at all.
        assert_eq!(step(Press, 200, 190, 5), None);
        // A pair stored closer than the gap (possible after unlocked edits):
        // the clamp would move press AGAINST the keypress, so it must no-op.
        assert_eq!(step(Press, 25, 20, -5), None);
    }

    #[test]
    fn locked_release_raise_clamps_to_keep_press_in_range() {
        let mut s = init();
        let mut pad = load_cell_pad(0);
        pad.buttons[0] = mk_loadcell_button("L", 195, 185);
        set_pads(&mut s, vec![pad]);
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false); // release 185 -> 190 (top of range minus gap)
        let cmds = take_commands(&mut s);
        assert_eq!(cmds.len(), 1);
        assert!(matches!(
            cmds[0],
            PadCommand::ThresholdPair {
                press: 200,
                release: 190,
                ..
            }
        ));
    }

    #[test]
    fn cursor_spans_mixed_single_and_dual_threshold_pads() {
        let mut s = init();
        set_pads(&mut s, vec![smx_pad(0, false), load_cell_pad(1)]);
        assert_eq!(total_bars(&s), 3 * FIXTURE_BUTTON_COUNT); // 4 FSR bars + 8 load-cell slots
        for _ in 0..FIXTURE_BUTTON_COUNT {
            apply_edit(&mut s, &ev(VirtualAction::p1_right), false); // step onto the load-cell pad
        }
        assert_eq!(selected_device(&s).map(|d| d.index), Some(1));
        // Its first slot is L's release threshold (a pair edit).
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        assert!(matches!(
            take_commands(&mut s)[0],
            PadCommand::ThresholdPair { button: 0, .. }
        ));
    }

    #[test]
    fn back_in_advanced_returns_to_simple_not_parent() {
        let mut s = with_pad();
        apply_edit(&mut s, &ev(VirtualAction::p1_start), false); // into Advanced
        // Back here only leaves Advanced (Handled), it must not exit the screen.
        assert_eq!(
            apply_edit(&mut s, &ev(VirtualAction::p1_back), false),
            EditResult::Handled
        );
        // A second Back, now at Simple, exits.
        assert_eq!(
            apply_edit(&mut s, &ev(VirtualAction::p1_back), false),
            EditResult::ExitToParent
        );
    }

    // ── Save box ──

    #[test]
    fn save_box_gated_on_availability() {
        let mut s = with_pad();
        begin_save(&mut s); // save_available defaults to false
        assert!(!is_saving(&s));
        set_save_available(&mut s, true);
        begin_save(&mut s);
        assert!(is_saving(&s));
    }

    #[test]
    fn save_key_input_filters_chars_and_caps_length() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        begin_save(&mut s);
        save_key_input(&mut s, false, Some("Hi! <there>_1"));
        assert!(save_name_nonempty(&s));
        // Fill past the cap; the name never exceeds MAX_PROFILE_NAME_LEN.
        save_key_input(&mut s, false, Some(&"x".repeat(40)));
        let draft = take_save(&mut s).unwrap();
        assert_eq!(draft.name.chars().count(), MAX_PROFILE_NAME_LEN);
        assert!(draft.name.starts_with("Hi there_1")); // punctuation dropped
        assert!(!is_saving(&s)); // take_save clears the box
    }

    #[test]
    fn save_confirm_requires_a_nonempty_name() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        begin_save(&mut s);
        // Empty name → Start is swallowed (Handled), no SaveRequested.
        assert_eq!(
            apply_edit(&mut s, &ev(VirtualAction::p1_start), false),
            EditResult::Handled
        );
        save_key_input(&mut s, false, Some("Soft"));
        assert_eq!(
            apply_edit(&mut s, &ev(VirtualAction::p1_start), false),
            EditResult::SaveRequested
        );
    }

    #[test]
    fn toggle_save_default_flips_the_flag() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        begin_save(&mut s);
        toggle_save_default(&mut s);
        assert!(take_save(&mut s).unwrap().set_default);
    }

    #[test]
    fn save_box_back_cancels() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        begin_save(&mut s);
        apply_edit(&mut s, &ev(VirtualAction::p1_back), false);
        assert!(!is_saving(&s));
    }

    // ── Profiles management list ──

    #[test]
    fn profiles_list_apply_set_default_and_delete_arming() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        begin_profiles(&mut s);
        assert!(is_profiles_mode(&s));
        set_profiles(
            &mut s,
            vec![
                ProfileListEntry {
                    name: "A".into(),
                    is_default: false,
                    is_active: false,
                },
                ProfileListEntry {
                    name: "B".into(),
                    is_default: true,
                    is_active: false,
                },
            ],
        );
        // Row 0 is "save new"; the first Down moves onto config "A".
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false);
        assert_eq!(selected_profile_name(&s).as_deref(), Some("A"));
        assert_eq!(
            apply_edit(&mut s, &ev(VirtualAction::p1_start), false),
            EditResult::ApplyProfile
        );
        assert_eq!(
            apply_edit(&mut s, &ev(VirtualAction::p1_select), false),
            EditResult::SetDefaultProfile
        );
        // Delete arms on the first press and confirms on the second.
        assert!(!delete_key(&mut s));
        assert!(delete_key(&mut s));
    }

    #[test]
    fn held_delete_requires_a_fresh_press_to_confirm_profile_deletion() {
        use crate::screens::select_music;
        use deadlib_platform::input::{KeyCode, RawKeyboardEvent};
        let mut pad = with_pad();
        set_save_available(&mut pad, true);
        begin_profiles(&mut pad);
        set_profiles(
            &mut pad,
            vec![ProfileListEntry {
                name: "Test Config".into(),
                is_default: false,
                is_active: false,
            }],
        );
        apply_edit(&mut pad, &ev(VirtualAction::p1_down), false);
        assert_eq!(selected_profile_name(&pad).as_deref(), Some("Test Config"));
        let mut state = select_music::init_placeholder();
        state.pad_config_overlay_visible = true;
        state.pad_config_overlay = pad;
        let mut effects = Vec::new();
        let mut key = RawKeyboardEvent {
            code: KeyCode::Delete,
            pressed: true,
            repeat: false,
            timestamp: std::time::Instant::now(),
            host_nanos: 0,
        };
        select_music::handle_raw_key_event(&mut state, Some(&key), None, &mut effects);
        assert!(state.pad_config_overlay.delete_armed);
        key.repeat = true;
        select_music::handle_raw_key_event(&mut state, Some(&key), None, &mut effects);
        assert!(
            state.pad_config_overlay.delete_armed,
            "a repeat must leave deletion awaiting a second physical press"
        );
        key.pressed = false;
        key.repeat = false;
        select_music::handle_raw_key_event(&mut state, Some(&key), None, &mut effects);
        assert!(state.pad_config_overlay.delete_armed);
        key.pressed = true;
        select_music::handle_raw_key_event(&mut state, Some(&key), None, &mut effects);
        assert!(!state.pad_config_overlay.delete_armed);
    }

    #[test]
    fn profiles_save_new_row_opens_the_save_box() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        begin_profiles(&mut s);
        set_profiles(
            &mut s,
            vec![ProfileListEntry {
                name: "A".into(),
                is_default: false,
                is_active: false,
            }],
        );
        // Cursor starts on row 0 ("save current as new"); Start opens the name box.
        assert_eq!(
            apply_edit(&mut s, &ev(VirtualAction::p1_start), false),
            EditResult::Handled
        );
        assert!(is_saving(&s));
    }

    #[test]
    fn delete_key_inert_on_save_new_row() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        begin_profiles(&mut s);
        set_profiles(
            &mut s,
            vec![ProfileListEntry {
                name: "A".into(),
                is_default: false,
                is_active: false,
            }],
        );
        // On the "save new" row there is nothing to delete.
        assert!(!delete_key(&mut s));
    }

    #[test]
    fn rename_prefills_name_and_default_from_cursor_config() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        begin_profiles(&mut s);
        set_profiles(
            &mut s,
            vec![ProfileListEntry {
                name: "Soft".into(),
                is_default: true,
                is_active: false,
            }],
        );
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false); // onto "Soft"
        begin_rename(&mut s);
        assert!(is_saving(&s));
        let draft = take_save(&mut s).unwrap();
        assert_eq!(draft.name, "Soft");
        assert_eq!(draft.rename_of.as_deref(), Some("Soft"));
        assert!(draft.set_default); // mirrors the entry's default flag
    }

    #[test]
    fn reset_modes_returns_to_simple_view() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        begin_profiles(&mut s);
        s.threshold_lock_off = true;
        reset_modes(&mut s);
        assert!(!is_profiles_mode(&s));
        assert!(!is_saving(&s));
        // Entering the editor always restores the press/release lock.
        assert!(!s.threshold_lock_off);
    }

    #[test]
    fn handle_input_is_inert_while_fsr_support_off() {
        // The prepared policy defaults to the disabled state the screen shows.
        // Directional input must not edit or queue commands then; otherwise they
        // would apply the next time FSRs are re-enabled.
        let mut s = with_pad();
        assert!(matches!(
            handle_input(&mut s, &ev(VirtualAction::p1_up), false),
            ThemeEffect::None
        ));
        assert!(matches!(
            handle_input(&mut s, &ev(VirtualAction::p1_right), false),
            ThemeEffect::None
        ));
        assert!(take_commands(&mut s).is_empty());
        // Back still exits to the parent screen.
        assert!(matches!(
            handle_input(&mut s, &ev(VirtualAction::p1_back), false),
            ThemeEffect::Navigate(_)
        ));
    }

    #[test]
    fn handle_input_edits_when_shell_enables_fsr_support() {
        let mut s = with_pad();
        set_fsr_enabled(&mut s, true);
        assert!(matches!(
            handle_input(&mut s, &ev(VirtualAction::p1_up), false),
            ThemeEffect::None
        ));
        assert!(!take_commands(&mut s).is_empty());
    }

    // ── Hold-to-repeat + tare ──

    include!("pad_config_tare_tests.rs");

    #[test]
    fn leaving_profiles_does_not_turn_navigation_into_threshold_edits() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        set_profiles(
            &mut s,
            vec![ProfileListEntry {
                name: "A".into(),
                is_default: false,
                is_active: false,
            }],
        );
        begin_profiles(&mut s);
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false);
        assert!(s.pending.is_empty());
        apply_edit(&mut s, &ev(VirtualAction::p1_back), false);
        assert!(!is_profiles_mode(&s));
        update(&mut s, 0.301);
        assert!(
            s.pending.is_empty(),
            "profile navigation became a hardware edit: {:?}",
            s.pending
        );
    }

    #[test]
    fn entering_advanced_drops_the_previous_views_hold() {
        let mut s = with_pad();
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        take_commands(&mut s);
        apply_edit(&mut s, &ev(VirtualAction::p1_start), false);
        assert!(s.advanced.is_some());
        update(&mut s, 0.301);
        assert!(
            s.pending.is_empty(),
            "old hold edited an advanced sensor: {:?}",
            s.pending
        );
    }

    fn modal_release_does_not_leave_cursor_repeating(rename: bool) {
        use crate::screens::select_music;
        use deadlib_platform::input::{KeyCode, RawKeyboardEvent};
        let mut pad = with_pad();
        set_save_available(&mut pad, true);
        set_profiles(
            &mut pad,
            vec![ProfileListEntry {
                name: "A".into(),
                is_default: false,
                is_active: false,
            }],
        );
        begin_profiles(&mut pad);
        apply_edit(&mut pad, &ev(VirtualAction::p1_down), false);
        if !rename {
            apply_edit(&mut pad, &ev_release(VirtualAction::p1_down), false);
            apply_edit(&mut pad, &ev(VirtualAction::p1_down), false);
            assert_eq!(pad.profiles_sel, 0);
            apply_edit(&mut pad, &ev(VirtualAction::p1_start), false);
        }
        let mut state = select_music::init_placeholder();
        state.pad_config_overlay_visible = true;
        state.pad_config_overlay = pad;
        let mut effects = Vec::new();
        let mut key = RawKeyboardEvent {
            code: KeyCode::KeyR,
            pressed: true,
            repeat: false,
            timestamp: std::time::Instant::now(),
            host_nanos: 0,
        };
        if rename {
            assert!(select_music::handle_raw_key_event(
                &mut state,
                Some(&key),
                None,
                &mut effects
            ));
        }
        assert!(is_saving(&state.pad_config_overlay));
        key.code = KeyCode::ArrowDown;
        key.pressed = false;
        // The shell does not map consumed raw keys into virtual release events.
        assert!(select_music::handle_raw_key_event(
            &mut state,
            Some(&key),
            None,
            &mut effects
        ));
        key.code = KeyCode::Escape;
        key.pressed = true;
        assert!(select_music::handle_raw_key_event(
            &mut state,
            Some(&key),
            None,
            &mut effects
        ));
        assert!(!is_saving(&state.pad_config_overlay));
        let selected = state.pad_config_overlay.profiles_sel;
        update(&mut state.pad_config_overlay, 0.301);
        assert_eq!(
            state.pad_config_overlay.profiles_sel, selected,
            "cursor moved after the direction was released in the name box"
        );
    }

    #[test]
    fn rename_modal_does_not_lose_direction_release() {
        modal_release_does_not_leave_cursor_repeating(true);
    }

    #[test]
    fn save_new_modal_does_not_lose_direction_release() {
        modal_release_does_not_leave_cursor_repeating(false);
    }

    #[test]
    fn disconnecting_the_advanced_pad_drops_its_hold() {
        let mut s = with_pad();
        set_pads(&mut s, vec![smx_pad(0, false), smx_pad(1, true)]);
        apply_edit(&mut s, &ev(VirtualAction::p1_start), false);
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        take_commands(&mut s);
        set_pads(&mut s, vec![smx_pad(1, true)]);
        assert!(s.advanced.is_none());
        update(&mut s, 0.301);
        assert!(
            take_commands(&mut s).is_empty(),
            "hold must not edit the remaining pad"
        );
    }

    #[test]
    fn disconnecting_all_pads_drops_the_hold_before_reconnection() {
        let mut s = with_pad();
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        take_commands(&mut s);
        set_pads(&mut s, Vec::new());
        set_pads(&mut s, vec![smx_pad(0, false)]);
        update(&mut s, 0.301);
        assert!(take_commands(&mut s).is_empty());
    }

    #[test]
    fn disabling_fsr_support_cancels_threshold_repeat() {
        let mut s = with_pad();
        set_fsr_enabled(&mut s, true);
        handle_input(&mut s, &ev(VirtualAction::p1_up), false);
        take_commands(&mut s);
        set_fsr_enabled(&mut s, false);
        update(&mut s, 0.301);
        assert!(take_commands(&mut s).is_empty());
        set_fsr_enabled(&mut s, true);
        update(&mut s, 1.0);
        assert!(take_commands(&mut s).is_empty());
    }

    #[test]
    fn save_default_toggle_ignores_keyboard_repeats() {
        use crate::screens::select_music;
        use deadlib_platform::input::{KeyCode, RawKeyboardEvent};
        let mut state = select_music::init_placeholder();
        state.pad_config_overlay_visible = true;
        state.pad_config_overlay = with_pad();
        set_save_available(&mut state.pad_config_overlay, true);
        begin_save(&mut state.pad_config_overlay);
        let mut effects = Vec::new();
        let mut key = RawKeyboardEvent {
            code: KeyCode::ArrowDown,
            pressed: true,
            repeat: false,
            timestamp: std::time::Instant::now(),
            host_nanos: 0,
        };
        assert!(select_music::handle_raw_key_event(
            &mut state,
            Some(&key),
            None,
            &mut effects
        ));
        assert!(
            state
                .pad_config_overlay
                .saving
                .as_ref()
                .unwrap()
                .set_default
        );
        key.repeat = true;
        assert!(select_music::handle_raw_key_event(
            &mut state,
            Some(&key),
            None,
            &mut effects
        ));
        assert!(
            state
                .pad_config_overlay
                .saving
                .as_ref()
                .unwrap()
                .set_default
        );
        key.repeat = false;
        key.pressed = false;
        assert!(select_music::handle_raw_key_event(
            &mut state,
            Some(&key),
            None,
            &mut effects
        ));
        key.pressed = true;
        assert!(select_music::handle_raw_key_event(
            &mut state,
            Some(&key),
            None,
            &mut effects
        ));
        assert!(
            !state
                .pad_config_overlay
                .saving
                .as_ref()
                .unwrap()
                .set_default
        );
    }

    fn ev_release(action: VirtualAction) -> InputEvent {
        ev_from(action, InputSource::Keyboard, false)
    }

    /// The pending threshold for the cursor pad's button 0, sensor 0.
    fn pending_threshold_value(s: &State) -> Option<u16> {
        current_sensor_threshold(s, s.pads[0].device_id, 0, 0)
    }

    #[test]
    fn held_raise_repeats_after_the_initial_delay_until_released() {
        let mut s = with_pad();
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        assert_eq!(pending_threshold_value(&s), Some(35));
        // Nothing repeats before the initial delay.
        update(&mut s, 0.1);
        assert_eq!(pending_threshold_value(&s), Some(35));
        // Crossing the delay steps once more (the pending edit carries forward).
        update(
            &mut s,
            HOLD_REPEAT_INITIAL_DELAY.as_secs_f32() - 0.1 + 0.001,
        );
        assert_eq!(pending_threshold_value(&s), Some(40));
        // Then once per interval. A repeat is scheduled with the interval in
        // force when the previous one fired, and each fire shortens the next.
        let slack = 0.001;
        let gap_after_next = s.held.expect("still held").interval;
        assert!(gap_after_next < HOLD_REPEAT_INTERVAL_START);
        update(&mut s, HOLD_REPEAT_INTERVAL_START.as_secs_f32() + slack);
        assert_eq!(pending_threshold_value(&s), Some(45));
        assert!(s.held.expect("still held").interval < gap_after_next);
        update(&mut s, gap_after_next.as_secs_f32() + slack);
        assert_eq!(pending_threshold_value(&s), Some(50));
        // Release stops it.
        apply_edit(&mut s, &ev_release(VirtualAction::p1_up), false);
        update(&mut s, 1.0);
        assert_eq!(pending_threshold_value(&s), Some(50));
    }

    #[test]
    fn hold_repeat_moves_the_cursor_and_pauses_in_modals() {
        let mut s = with_pad();
        apply_edit(&mut s, &ev(VirtualAction::p1_right), false);
        assert_eq!(s.selected, 1);
        update(&mut s, HOLD_REPEAT_INITIAL_DELAY.as_secs_f32() + 0.001);
        assert_eq!(s.selected, 2);
        // Opening the profiles list drops the hold: no cursor drift behind it.
        set_save_available(&mut s, true);
        begin_profiles(&mut s);
        update(&mut s, 1.0);
        assert_eq!(s.selected, 2);
        // The name box ignores holds entirely: Down toggles the default once
        // on the press, and holding it doesn't keep flipping it.
        begin_save(&mut s);
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false);
        assert!(s.saving.as_ref().is_some_and(|d| d.set_default));
        update(&mut s, 1.0);
        assert!(s.saving.as_ref().is_some_and(|d| d.set_default));
    }

    #[test]
    fn profiles_list_hold_repeats_the_cursor() {
        let mut s = with_pad();
        set_save_available(&mut s, true);
        set_profiles(
            &mut s,
            (0..5)
                .map(|i| ProfileListEntry {
                    name: format!("cfg{i}"),
                    is_default: false,
                    is_active: false,
                })
                .collect(),
        );
        begin_profiles(&mut s);
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false);
        assert_eq!(s.profiles_sel, 1);
        update(&mut s, HOLD_REPEAT_INITIAL_DELAY.as_secs_f32() + 0.001);
        assert_eq!(s.profiles_sel, 2);
        update(&mut s, HOLD_REPEAT_INTERVAL_START.as_secs_f32());
        assert_eq!(s.profiles_sel, 3);
        apply_edit(&mut s, &ev_release(VirtualAction::p1_down), false);
        update(&mut s, 1.0);
        assert_eq!(s.profiles_sel, 3);
    }

    #[test]
    fn up_plus_down_tares_the_cursor_panel_to_its_reading() {
        let mut s = with_pad();
        for (i, sv) in s.pads[0].buttons[0].sensors.iter_mut().enumerate() {
            sv.raw_value = 100 + i as u16 * 10;
        }
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false);
        let mut got: Vec<(usize, u16)> = take_commands(&mut s)
            .into_iter()
            .map(|c| match c {
                PadCommand::Threshold {
                    button: 0,
                    sensor: Some(fw),
                    value,
                    ..
                } => (fw, value),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        got.sort_unstable();
        // Every sensor lands on its own reading, not a shared panel value.
        assert_eq!(got, vec![(0, 100), (1, 110), (2, 120), (3, 130)]);
        // The chord is one-shot: neither held key keeps stepping.
        update(&mut s, 1.0);
        assert!(take_commands(&mut s).is_empty());
        // Releasing one key and pressing it again re-chords (still both held).
        apply_edit(&mut s, &ev_release(VirtualAction::p1_down), false);
        s.pads[0].buttons[0].sensors[0].raw_value = 90;
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false);
        assert_eq!(
            current_sensor_threshold(&s, s.pads[0].device_id, 0, 0),
            Some(90)
        );
    }

    #[test]
    fn simple_step_shifts_each_sensor_separately_and_clamps() {
        let mut s = with_pad();
        // Sensors tuned apart in Advanced: 30 / 40 / 50 / 248 (near the 250 cap).
        let thresholds = [30u16, 40, 50, 248];
        for (sv, t) in s.pads[0].buttons[0].sensors.iter_mut().zip(thresholds) {
            sv.raw_threshold = t;
        }
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        let dev = s.pads[0].device_id;
        let pending = |s: &State| -> Vec<Option<u16>> {
            (0..4)
                .map(|fw| current_sensor_threshold(s, dev, 0, fw))
                .collect()
        };
        assert_eq!(pending(&s), vec![Some(35), Some(45), Some(55), Some(250)]);
        // A held repeat keeps stepping from the pending values, per sensor;
        // the sensor already at the cap stays there (no new command).
        update(&mut s, HOLD_REPEAT_INITIAL_DELAY.as_secs_f32() + 0.001);
        assert_eq!(pending(&s), vec![Some(40), Some(50), Some(60), Some(250)]);
        assert_eq!(take_commands(&mut s).len(), 4);
    }

    #[test]
    fn up_plus_down_in_advanced_tares_the_focused_sensor() {
        let mut s = with_pad();
        apply_edit(&mut s, &ev(VirtualAction::p1_start), false);
        assert!(s.advanced.is_some());
        s.pads[0].buttons[0].sensors[0].raw_value = 77;
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false);
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        let cmds = take_commands(&mut s);
        assert!(
            matches!(
                cmds[..],
                [PadCommand::Threshold {
                    button: 0,
                    sensor: Some(0),
                    value: 77,
                    ..
                }]
            ),
            "{cmds:?}"
        );
    }

    #[test]
    fn tare_on_a_load_cell_slot_moves_only_the_focused_threshold() {
        let mut s = init();
        set_pads(&mut s, vec![load_cell_pad(0)]);
        // Landing slot is button 0's release (low) threshold.
        s.pads[0].buttons[0].aggregate_value = 50;
        apply_edit(&mut s, &ev(VirtualAction::p1_down), false);
        apply_edit(&mut s, &ev(VirtualAction::p1_up), false);
        let cmds = take_commands(&mut s);
        assert!(
            matches!(
                cmds[..],
                [PadCommand::ThresholdPair {
                    button: 0,
                    press: 80,
                    release: 50,
                    ..
                }]
            ),
            "{cmds:?}"
        );
    }

    #[test]
    fn zero_key_tares_like_the_chord() {
        let mut s = with_pad();
        set_fsr_enabled(&mut s, true);
        s.pads[0].buttons[0].sensors[0].raw_value = 66;
        let now = Instant::now();
        let key = |code: KeyCode, repeat: bool| RawKeyboardEvent {
            code,
            pressed: true,
            repeat,
            timestamp: now,
            host_nanos: 0,
        };
        // OS auto-repeat of a held 0 is ignored; a fresh press tares.
        assert!(!handle_raw_key_event(&mut s, &key(KeyCode::Digit0, true)));
        assert!(take_commands(&mut s).is_empty());
        assert!(handle_raw_key_event(&mut s, &key(KeyCode::Numpad0, false)));
        assert_eq!(
            current_sensor_threshold(&s, s.pads[0].device_id, 0, 0),
            Some(66)
        );
        // Other keys pass through.
        assert!(!handle_raw_key_event(&mut s, &key(KeyCode::Digit1, false)));
    }
}
