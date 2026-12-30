//! Bindings, action mapping, debouncing, and song-time input interpretation.

use std::sync::OnceLock;
use std::time::Instant;

use deadlib_platform::input::PadDir;
use deadsync_core::input::{InputSource, Lane};
use deadsync_core::session_flow::GameFlag;
use deadsync_core::song_time::SongTimeNs;

pub mod bindings;
mod callback_input;
pub mod debounce;
pub mod devices;
pub mod fsr;
pub mod keymap;
mod menu_lr_chord;
pub mod practice;

pub use bindings::{
    DEFAULT_KEYMAP_INI_LINES, binding_to_token, cleared_keymap, default_binding_for_action,
    default_key_for_action, default_keymap, editable_key_binding_slot_indices, keycode_to_token,
    keymap_ini_lines, load_keymap_from_ini_entries, parse_binding_token, parse_keycode,
    parse_keycode_to_key, parse_pad_code, parse_pad_device_binding, parse_pad_dir_binding,
    protected_default_key_for_action, restore_available_default_bindings,
    updated_keymap_unique_gamepad, updated_keymap_unique_keyboard,
    write_default_keymap_ini_section, write_keymap_ini_section,
};
pub use callback_input::{CallbackInputState, HeldCallbackInputs, song_lua_device_names};
pub use keymap::{
    InputBinding, Keymap, PhysicalInput, any_player_has_dedicated_menu_buttons_for_mode,
    any_player_has_four_way_menu_buttons, any_player_has_three_key_menu_buttons, get_keymap,
    set_keymap, with_keymap,
};
pub use menu_lr_chord::MenuLrChord;

/// Dedicated RE:Flex player slots follow the native device namespace.
/// These IDs are persisted in DeadSync's bindings and must remain stable.
pub const REFLEX_PAD_ID_BASE: usize = deadlib_platform::input::NATIVE_PAD_ID_COUNT_CAP;
/// DeadSync preallocates input state for native devices and two RE:Flex players.
pub const PAD_ID_COUNT_CAP: usize = REFLEX_PAD_ID_BASE + 2;

pub const INPUT_SLOT_INVALID: u32 = u32::MAX;
pub const INPUT_DEBOUNCE_MIN_SECONDS: f32 = 0.0;
pub const INPUT_DEBOUNCE_MAX_SECONDS: f32 = 0.2;
pub type ButtonLabeler = fn(usize, u32) -> Option<String>;
static BUTTON_LABELER: OnceLock<ButtonLabeler> = OnceLock::new();

/// Install the process input backend's friendly raw-button label provider.
/// The shell calls this once during backend startup; themes only consume the
/// backend-neutral lookup.
pub fn set_button_labeler(labeler: ButtonLabeler) -> bool {
    BUTTON_LABELER.set(labeler).is_ok()
}

#[inline(always)]
pub fn raw_button_label(device: usize, code: u32) -> Option<String> {
    BUTTON_LABELER
        .get()
        .and_then(|labeler| labeler(device, code))
}

#[inline(always)]
#[must_use]
pub const fn clamp_input_debounce_seconds(seconds: f32) -> f32 {
    seconds.clamp(INPUT_DEBOUNCE_MIN_SECONDS, INPUT_DEBOUNCE_MAX_SECONDS)
}

#[must_use]
pub fn parse_input_debounce_seconds(raw: &str) -> Option<f32> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let millis = raw
        .as_bytes()
        .get(raw.len().saturating_sub(2)..)
        .filter(|suffix| suffix.eq_ignore_ascii_case(b"ms"))
        .and_then(|_| raw.get(..raw.len() - 2));
    if let Some(ms) = millis {
        return ms
            .trim()
            .parse::<f32>()
            .ok()
            .map(|n| clamp_input_debounce_seconds(n / 1000.0));
    }
    raw.parse::<f32>().ok().map(|n| {
        let seconds = if n > 1.0 { n / 1000.0 } else { n };
        clamp_input_debounce_seconds(seconds)
    })
}

/// Apply ITGmania's game-button-to-menu-button mapping.
///
/// Pump panels use ITGmania's secondary menu mapping unless only dedicated menu
/// buttons are allowed.
#[inline(always)]
#[must_use]
pub const fn menu_action(
    action: VirtualAction,
    game: GameFlag,
    only_dedicated_menu_buttons: bool,
) -> VirtualAction {
    match (game, only_dedicated_menu_buttons, action) {
        (GameFlag::Pump, false, VirtualAction::p1_down) => VirtualAction::p1_menu_up,
        (GameFlag::Pump, false, VirtualAction::p1_up) => VirtualAction::p1_menu_down,
        (GameFlag::Pump, false, VirtualAction::p1_center) => VirtualAction::p1_start,
        (GameFlag::Pump, false, VirtualAction::p2_down) => VirtualAction::p2_menu_up,
        (GameFlag::Pump, false, VirtualAction::p2_up) => VirtualAction::p2_menu_down,
        (GameFlag::Pump, false, VirtualAction::p2_center) => VirtualAction::p2_start,
        _ => action,
    }
}

#[inline(always)]
#[must_use]
pub fn parse_pad_dir(name: &str) -> Option<PadDir> {
    match name {
        "Up" => Some(PadDir::Up),
        "Down" => Some(PadDir::Down),
        "Left" => Some(PadDir::Left),
        "Right" => Some(PadDir::Right),
        _ => None,
    }
}

/// Low-level gamepad binding to a platform-specific element code.
///
/// - `code_u32` is the emitted `PadCode(u32)` from `PadEvent::RawButton`.
/// - `device` is an optional runtime `PadId` index from `usize::from(id)`.
/// - `uuid` is an optional per-device stable identifier produced by the backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GamepadCodeBinding {
    pub code_u32: u32,
    pub device: Option<usize>,
    pub uuid: Option<[u8; 16]>,
}

#[must_use]
pub fn gamepad_code_binding_to_token(binding: GamepadCodeBinding) -> String {
    const BASE_LEN: usize = "PadCode[0x00000000]".len();
    const UUID_LEN: usize = 33;

    let device_len = binding.device.map_or(0, |mut device| {
        let mut digits = 1;
        while device >= 10 {
            device /= 10;
            digits += 1;
        }
        digits + 1
    });
    let capacity = BASE_LEN + device_len + if binding.uuid.is_some() { UUID_LEN } else { 0 };
    let mut s = String::with_capacity(capacity);
    write_gamepad_code_binding_token(&mut s, binding);
    s
}

fn write_gamepad_code_binding_token(s: &mut String, binding: GamepadCodeBinding) {
    use std::fmt::Write;
    let _ = write!(s, "PadCode[0x{:08X}]", binding.code_u32);
    if let Some(device) = binding.device {
        let _ = write!(s, "@{device}");
    }
    if let Some(uuid) = binding.uuid {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        s.push('#');
        for &byte in &uuid {
            s.push(char::from(HEX[usize::from(byte >> 4)]));
            s.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
}

pub fn parse_gamepad_code_binding(t: &str) -> Option<GamepadCodeBinding> {
    let rest = t.strip_prefix("PadCode[")?;
    let end = rest.find(']')?;
    let code_str = &rest[..end];
    let mut tail = &rest[end + 1..];

    let code_u32 = if let Some(hex) = code_str
        .strip_prefix("0x")
        .or_else(|| code_str.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        code_str.parse::<u32>().ok()?
    };

    let mut device = None;
    let mut uuid = None;
    loop {
        if let Some(rest) = tail.strip_prefix('@') {
            let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits_len == 0 {
                break;
            }
            if let Ok(dev_idx) = rest[..digits_len].parse::<usize>() {
                device = Some(dev_idx);
            }
            tail = &rest[digits_len..];
            continue;
        }
        if let Some(rest) = tail.strip_prefix('#') {
            let hex_len = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
            if hex_len == 32 {
                let mut bytes = [0u8; 16];
                // The scan validated all 32 ASCII hex digits. Their low nibble
                // plus nine for a letter is the hex value, in either case.
                let digit = |byte: u8| (byte & 15) + 9 * (byte >> 6);
                for (byte, pair) in bytes
                    .iter_mut()
                    .zip(rest.as_bytes()[..32].as_chunks::<2>().0)
                {
                    *byte = (digit(pair[0]) << 4) | digit(pair[1]);
                }
                uuid = Some(bytes);
            }
            tail = &rest[hex_len..];
            continue;
        }
        break;
    }

    Some(GamepadCodeBinding {
        code_u32,
        device,
        uuid,
    })
}

#[derive(Clone, Copy, Debug)]
pub struct InputEdge {
    pub lane: Lane,
    pub input_slot: u32,
    pub pressed: bool,
    pub source: InputSource,
    pub record_replay: bool,
    // Real-time timestamps for latency tracing. Filled in by gameplay when the
    // edge is accepted for lane processing.
    pub captured_at: Instant,
    pub captured_host_nanos: u64,
    pub stored_at: Instant,
    pub emitted_at: Instant,
    pub queued_at: Instant,
    // Integer song time for this edge, in nanoseconds. Live input may leave this
    // invalid until gameplay resolves the physical timestamp against the frame's
    // song-clock snapshot.
    pub event_music_time_ns: SongTimeNs,
}

#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum VirtualAction {
    p1_up,
    p1_down,
    p1_left,
    p1_right,
    p1_start,
    p1_back,
    p1_menu_up,
    p1_menu_down,
    p1_menu_left,
    p1_menu_right,
    p1_select,
    p1_operator,
    p1_restart,
    p2_up,
    p2_down,
    p2_left,
    p2_right,
    p2_start,
    p2_back,
    p2_menu_up,
    p2_menu_down,
    p2_menu_left,
    p2_menu_right,
    p2_select,
    p2_operator,
    p2_restart,
    // System (non-player-scoped) tier.
    system_fast_forward,
    system_slow_down,
    p1_center,
    p2_center,
    p1_coin,
    p2_coin,
}

impl VirtualAction {
    pub const COUNT: usize = Self::p2_coin as usize + 1;

    #[inline(always)]
    #[must_use]
    pub const fn from_ix(ix: usize) -> Option<Self> {
        match ix {
            0 => Some(Self::p1_up),
            1 => Some(Self::p1_down),
            2 => Some(Self::p1_left),
            3 => Some(Self::p1_right),
            4 => Some(Self::p1_start),
            5 => Some(Self::p1_back),
            6 => Some(Self::p1_menu_up),
            7 => Some(Self::p1_menu_down),
            8 => Some(Self::p1_menu_left),
            9 => Some(Self::p1_menu_right),
            10 => Some(Self::p1_select),
            11 => Some(Self::p1_operator),
            12 => Some(Self::p1_restart),
            13 => Some(Self::p2_up),
            14 => Some(Self::p2_down),
            15 => Some(Self::p2_left),
            16 => Some(Self::p2_right),
            17 => Some(Self::p2_start),
            18 => Some(Self::p2_back),
            19 => Some(Self::p2_menu_up),
            20 => Some(Self::p2_menu_down),
            21 => Some(Self::p2_menu_left),
            22 => Some(Self::p2_menu_right),
            23 => Some(Self::p2_select),
            24 => Some(Self::p2_operator),
            25 => Some(Self::p2_restart),
            26 => Some(Self::system_fast_forward),
            27 => Some(Self::system_slow_down),
            28 => Some(Self::p1_center),
            29 => Some(Self::p2_center),
            30 => Some(Self::p1_coin),
            31 => Some(Self::p2_coin),
            _ => None,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn ix(self) -> usize {
        self as usize
    }

    #[inline(always)]
    #[must_use]
    pub const fn bit(self) -> u32 {
        1u32 << (self.ix() as u32)
    }

    /// True for the non-player-scoped `System` tier actions. These are excluded
    /// from the normalized input-event pipeline and the per-player Mappings
    /// screen; they are consumed directly via keymap lookups (e.g. Tab
    /// acceleration).
    #[inline(always)]
    #[must_use]
    pub const fn is_system(self) -> bool {
        matches!(self, Self::system_fast_forward | Self::system_slow_down)
    }

    #[inline(always)]
    #[must_use]
    pub const fn is_gameplay_arrow(self) -> bool {
        matches!(
            self,
            Self::p1_up
                | Self::p1_down
                | Self::p1_left
                | Self::p1_right
                | Self::p2_up
                | Self::p2_down
                | Self::p2_left
                | Self::p2_right
                | Self::p1_center
                | Self::p2_center
        )
    }

    #[inline(always)]
    #[must_use]
    pub const fn secondary_menu(self) -> Option<Self> {
        match self {
            Self::p1_up => Some(Self::p1_menu_up),
            Self::p1_down => Some(Self::p1_menu_down),
            Self::p1_left => Some(Self::p1_menu_left),
            Self::p1_right => Some(Self::p1_menu_right),
            Self::p2_up => Some(Self::p2_menu_up),
            Self::p2_down => Some(Self::p2_menu_down),
            Self::p2_left => Some(Self::p2_menu_left),
            Self::p2_right => Some(Self::p2_menu_right),
            _ => None,
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn primary_from_menu_alias(self) -> Option<Self> {
        match self {
            Self::p1_menu_up => Some(Self::p1_up),
            Self::p1_menu_down => Some(Self::p1_down),
            Self::p1_menu_left => Some(Self::p1_left),
            Self::p1_menu_right => Some(Self::p1_right),
            Self::p2_menu_up => Some(Self::p2_up),
            Self::p2_menu_down => Some(Self::p2_down),
            Self::p2_menu_left => Some(Self::p2_left),
            Self::p2_menu_right => Some(Self::p2_right),
            _ => None,
        }
    }
}

pub const ALL_VIRTUAL_ACTIONS: [VirtualAction; VirtualAction::COUNT] = [
    VirtualAction::p1_back,
    VirtualAction::p1_down,
    VirtualAction::p1_left,
    VirtualAction::p1_menu_down,
    VirtualAction::p1_menu_left,
    VirtualAction::p1_menu_right,
    VirtualAction::p1_menu_up,
    VirtualAction::p1_operator,
    VirtualAction::p1_restart,
    VirtualAction::p1_right,
    VirtualAction::p1_select,
    VirtualAction::p1_start,
    VirtualAction::p1_up,
    VirtualAction::p2_back,
    VirtualAction::p2_down,
    VirtualAction::p2_left,
    VirtualAction::p2_menu_down,
    VirtualAction::p2_menu_left,
    VirtualAction::p2_menu_right,
    VirtualAction::p2_menu_up,
    VirtualAction::p2_operator,
    VirtualAction::p2_restart,
    VirtualAction::p2_right,
    VirtualAction::p2_select,
    VirtualAction::p2_start,
    VirtualAction::p2_up,
    VirtualAction::system_fast_forward,
    VirtualAction::system_slow_down,
    VirtualAction::p1_center,
    VirtualAction::p2_center,
    VirtualAction::p1_coin,
    VirtualAction::p2_coin,
];

/// Raw system actions, compiled separately from debounced logical actions.
pub const SYSTEM_ACTION_MASK: u32 =
    VirtualAction::system_fast_forward.bit() | VirtualAction::system_slow_down.bit();

#[inline(always)]
#[must_use]
fn action_from_ini_key_lower(key: &str) -> Option<VirtualAction> {
    use VirtualAction::{
        p1_back, p1_down, p1_left, p1_menu_down, p1_menu_left, p1_menu_right, p1_menu_up,
        p1_operator, p1_restart, p1_right, p1_select, p1_start, p1_up, p2_back, p2_down, p2_left,
        p2_menu_down, p2_menu_left, p2_menu_right, p2_menu_up, p2_operator, p2_restart, p2_right,
        p2_select, p2_start, p2_up,
    };
    match key {
        "p1_up" => Some(p1_up),
        "p1_down" => Some(p1_down),
        "p1_left" => Some(p1_left),
        "p1_right" => Some(p1_right),
        "p1_start" => Some(p1_start),
        "p1_back" => Some(p1_back),
        "p1_menuup" => Some(p1_menu_up),
        "p1_menudown" => Some(p1_menu_down),
        "p1_menuleft" => Some(p1_menu_left),
        "p1_menuright" => Some(p1_menu_right),
        "p1_select" => Some(p1_select),
        "p1_operator" => Some(p1_operator),
        "p1_restart" => Some(p1_restart),
        "p2_up" => Some(p2_up),
        "p2_down" => Some(p2_down),
        "p2_left" => Some(p2_left),
        "p2_right" => Some(p2_right),
        "p2_start" => Some(p2_start),
        "p2_back" => Some(p2_back),
        "p2_menuup" => Some(p2_menu_up),
        "p2_menudown" => Some(p2_menu_down),
        "p2_menuleft" => Some(p2_menu_left),
        "p2_menuright" => Some(p2_menu_right),
        "p2_select" => Some(p2_select),
        "p2_operator" => Some(p2_operator),
        "p2_restart" => Some(p2_restart),
        "p1_center" => Some(VirtualAction::p1_center),
        "p2_center" => Some(VirtualAction::p2_center),
        "p1_coin" => Some(VirtualAction::p1_coin),
        "p2_coin" => Some(VirtualAction::p2_coin),
        "system_fastforward" => Some(VirtualAction::system_fast_forward),
        "system_slowdown" => Some(VirtualAction::system_slow_down),
        _ => None,
    }
}

const INI_ACTION_KEY_MAX_BYTES: usize = "system_fastforward".len();

#[inline(always)]
fn action_from_ini_key(key: &str) -> Option<VirtualAction> {
    if key.len() > INI_ACTION_KEY_MAX_BYTES {
        return None;
    }
    let mut normalized = [0u8; INI_ACTION_KEY_MAX_BYTES];
    normalized[..key.len()].copy_from_slice(key.as_bytes());
    normalized[..key.len()].make_ascii_lowercase();
    let normalized =
        std::str::from_utf8(&normalized[..key.len()]).expect("ASCII case folding preserves UTF-8");
    action_from_ini_key_lower(normalized)
}

#[inline(always)]
#[must_use]
pub const fn action_to_ini_key(action: VirtualAction) -> &'static str {
    use VirtualAction::{
        p1_back, p1_down, p1_left, p1_menu_down, p1_menu_left, p1_menu_right, p1_menu_up,
        p1_operator, p1_restart, p1_right, p1_select, p1_start, p1_up, p2_back, p2_down, p2_left,
        p2_menu_down, p2_menu_left, p2_menu_right, p2_menu_up, p2_operator, p2_restart, p2_right,
        p2_select, p2_start, p2_up,
    };
    match action {
        p1_up => "P1_Up",
        p1_down => "P1_Down",
        p1_left => "P1_Left",
        p1_right => "P1_Right",
        p1_start => "P1_Start",
        p1_back => "P1_Back",
        p1_menu_up => "P1_MenuUp",
        p1_menu_down => "P1_MenuDown",
        p1_menu_left => "P1_MenuLeft",
        p1_menu_right => "P1_MenuRight",
        p1_select => "P1_Select",
        p1_operator => "P1_Operator",
        p1_restart => "P1_Restart",
        p2_up => "P2_Up",
        p2_down => "P2_Down",
        p2_left => "P2_Left",
        p2_right => "P2_Right",
        p2_start => "P2_Start",
        p2_back => "P2_Back",
        p2_menu_up => "P2_MenuUp",
        p2_menu_down => "P2_MenuDown",
        p2_menu_left => "P2_MenuLeft",
        p2_menu_right => "P2_MenuRight",
        p2_select => "P2_Select",
        p2_operator => "P2_Operator",
        p2_restart => "P2_Restart",
        VirtualAction::system_fast_forward => "System_FastForward",
        VirtualAction::system_slow_down => "System_SlowDown",
        VirtualAction::p1_center => "P1_Center",
        VirtualAction::p2_center => "P2_Center",
        VirtualAction::p1_coin => "P1_Coin",
        VirtualAction::p2_coin => "P2_Coin",
    }
}

const SECONDARY_MENU_SOURCE_MASK: u32 = VirtualAction::p1_up.bit()
    | VirtualAction::p1_down.bit()
    | VirtualAction::p1_left.bit()
    | VirtualAction::p1_right.bit()
    | VirtualAction::p2_up.bit()
    | VirtualAction::p2_down.bit()
    | VirtualAction::p2_left.bit()
    | VirtualAction::p2_right.bit();

#[inline(always)]
#[must_use]
pub const fn secondary_menu_mask(mask: u32) -> u32 {
    (mask & SECONDARY_MENU_SOURCE_MASK) << 6
}

fn normalized_actions(direct_mask: u32, pressed: bool) -> impl Iterator<Item = VirtualAction> {
    let secondary_mask = secondary_menu_mask(direct_mask);
    let masks = if pressed {
        [direct_mask & !secondary_mask, 0]
    } else {
        [direct_mask, secondary_mask & !direct_mask]
    };
    masks.into_iter().flat_map(|mut mask| {
        std::iter::from_fn(move || {
            if mask == 0 {
                return None;
            }
            let action = VirtualAction::from_ix(mask.trailing_zeros() as usize);
            mask &= mask - 1;
            action
        })
    })
}

#[inline(always)]
#[must_use]
pub const fn lane_from_action(action: VirtualAction) -> Option<Lane> {
    match action {
        VirtualAction::p1_left => Some(Lane::Left),
        VirtualAction::p1_down => Some(Lane::Down),
        VirtualAction::p1_up => Some(Lane::Up),
        VirtualAction::p1_right => Some(Lane::Right),
        VirtualAction::p2_left => Some(Lane::P2Left),
        VirtualAction::p2_down => Some(Lane::P2Down),
        VirtualAction::p2_up => Some(Lane::P2Up),
        VirtualAction::p2_right => Some(Lane::P2Right),
        VirtualAction::p1_center => Some(Lane::Col8),
        VirtualAction::p2_center => Some(Lane::Col9),
        _ => None,
    }
}

#[inline(always)]
#[must_use]
pub const fn lane_from_column(column: usize) -> Option<Lane> {
    match column {
        0 => Some(Lane::Left),
        1 => Some(Lane::Down),
        2 => Some(Lane::Up),
        3 => Some(Lane::Right),
        4 => Some(Lane::P2Left),
        5 => Some(Lane::P2Down),
        6 => Some(Lane::P2Up),
        7 => Some(Lane::P2Right),
        8 => Some(Lane::Col8),
        9 => Some(Lane::Col9),
        10 => Some(Lane::Col10),
        11 => Some(Lane::Col11),
        12 => Some(Lane::Col12),
        13 => Some(Lane::Col13),
        14 => Some(Lane::Col14),
        15 => Some(Lane::Col15),
        16 => Some(Lane::Col16),
        17 => Some(Lane::Col17),
        18 => Some(Lane::Col18),
        19 => Some(Lane::Col19),
        _ => None,
    }
}

#[inline(always)]
#[must_use]
pub const fn pad_dir_from_action(action: VirtualAction) -> Option<PadDir> {
    match action {
        VirtualAction::p1_left | VirtualAction::p2_left => Some(PadDir::Left),
        VirtualAction::p1_right | VirtualAction::p2_right => Some(PadDir::Right),
        VirtualAction::p1_up | VirtualAction::p2_up => Some(PadDir::Up),
        VirtualAction::p1_down | VirtualAction::p2_down => Some(PadDir::Down),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct InputEvent {
    pub action: VirtualAction,
    pub input_slot: u32,
    pub pressed: bool,
    pub source: InputSource,
    // Timestamp of the raw input edge before debounce filtering.
    pub timestamp: Instant,
    // Raw edge time in the shared native host clock, before debounce or queuing.
    // Live gameplay requires a nonzero timestamp; 0 means no host stamp exists.
    // `timestamp` remains the corresponding Instant for UI and debounce timing.
    pub timestamp_host_nanos: u64,
    // Timestamp at which the edge entered the debounce store on the main input path.
    pub stored_at: Instant,
    // Timestamp at which the debounced/normalized input event was emitted.
    pub emitted_at: Instant,
}

impl InputEvent {
    #[inline(always)]
    #[must_use]
    pub const fn new(
        action: VirtualAction,
        input_slot: u32,
        pressed: bool,
        source: InputSource,
        timestamp: Instant,
        timestamp_host_nanos: u64,
        stored_at: Instant,
        emitted_at: Instant,
    ) -> Self {
        Self {
            action,
            input_slot,
            pressed,
            source,
            timestamp,
            timestamp_host_nanos,
            stored_at,
            emitted_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ALL_VIRTUAL_ACTIONS, GamepadCodeBinding, Lane, VirtualAction, action_from_ini_key,
        action_to_ini_key, clamp_input_debounce_seconds, gamepad_code_binding_to_token,
        lane_from_action, lane_from_column, normalized_actions, pad_dir_from_action,
        parse_gamepad_code_binding, parse_input_debounce_seconds, parse_pad_dir, raw_button_label,
        secondary_menu_mask, set_button_labeler,
    };
    use deadlib_platform::input::PadDir;

    fn normalized(mask: u32, pressed: bool) -> Vec<(VirtualAction, bool)> {
        normalized_actions(mask, pressed)
            .map(|action| (action, pressed))
            .collect()
    }

    #[test]
    fn backend_button_labeler_stays_behind_input_contract() {
        fn label(device: usize, code: u32) -> Option<String> {
            Some(format!("Pad {device} Button {code}"))
        }

        assert!(set_button_labeler(label));
        assert_eq!(raw_button_label(2, 7).as_deref(), Some("Pad 2 Button 7"));
    }

    #[test]
    fn lane_indices_are_stable() {
        assert_eq!(Lane::Left.index(), 0);
        assert_eq!(Lane::P2Right.index(), 7);
    }

    #[test]
    fn pad_dir_names_match_config_tokens() {
        assert_eq!(parse_pad_dir("Up"), Some(PadDir::Up));
        assert_eq!(parse_pad_dir("Down"), Some(PadDir::Down));
        assert_eq!(parse_pad_dir("Left"), Some(PadDir::Left));
        assert_eq!(parse_pad_dir("Right"), Some(PadDir::Right));
        assert_eq!(parse_pad_dir("up"), None);
        assert_eq!(parse_pad_dir(""), None);
    }

    #[test]
    fn input_debounce_clamp_matches_config_range() {
        assert_eq!(clamp_input_debounce_seconds(-1.0), 0.0);
        assert_eq!(clamp_input_debounce_seconds(0.1), 0.1);
        assert_eq!(clamp_input_debounce_seconds(1.0), 0.2);
    }

    #[test]
    fn input_debounce_parses_config_units() {
        assert_eq!(parse_input_debounce_seconds("20ms"), Some(0.02));
        assert_eq!(parse_input_debounce_seconds("20mS"), Some(0.02));
        assert_eq!(parse_input_debounce_seconds(" 200MS "), Some(0.2));
        assert_eq!(parse_input_debounce_seconds("0.05"), Some(0.05));
        assert_eq!(parse_input_debounce_seconds("50"), Some(0.05));
        assert_eq!(parse_input_debounce_seconds("500ms"), Some(0.2));
        assert_eq!(parse_input_debounce_seconds("-25Ms"), Some(0.0));
        assert_eq!(parse_input_debounce_seconds(""), None);
        assert_eq!(parse_input_debounce_seconds("ms"), None);
        assert_eq!(parse_input_debounce_seconds("100milliseconds"), None);
        assert_eq!(parse_input_debounce_seconds("fast"), None);
    }

    #[test]
    fn gamepad_code_binding_keeps_optional_device_filters() {
        let binding = GamepadCodeBinding {
            code_u32: 42,
            device: Some(3),
            uuid: Some([1; 16]),
        };
        assert_eq!(binding.code_u32, 42);
        assert_eq!(binding.device, Some(3));
        assert_eq!(binding.uuid, Some([1; 16]));
    }

    #[test]
    fn gamepad_code_bindings_parse_config_tokens() {
        assert_eq!(
            parse_gamepad_code_binding("PadCode[42]"),
            Some(GamepadCodeBinding {
                code_u32: 42,
                device: None,
                uuid: None,
            })
        );
        assert_eq!(
            parse_gamepad_code_binding("PadCode[0x00000001]@2"),
            Some(GamepadCodeBinding {
                code_u32: 1,
                device: Some(2),
                uuid: None,
            })
        );
        assert_eq!(
            parse_gamepad_code_binding("PadCode[0xFF]#00112233AABBCCDDEEFF001122334455"),
            Some(GamepadCodeBinding {
                code_u32: 0xFF,
                device: None,
                uuid: Some([
                    0x00, 0x11, 0x22, 0x33, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x00, 0x11, 0x22,
                    0x33, 0x44, 0x55,
                ]),
            })
        );
        assert_eq!(parse_gamepad_code_binding("PadCode[]"), None);
        assert_eq!(parse_gamepad_code_binding("PadCode[xyz]"), None);
        assert_eq!(parse_gamepad_code_binding("NotPadCode[0x01]"), None);
    }

    #[test]
    fn gamepad_code_bindings_round_trip_config_tokens() {
        let cases = [
            GamepadCodeBinding {
                code_u32: 0xDEAD_BEEF,
                device: None,
                uuid: None,
            },
            GamepadCodeBinding {
                code_u32: 42,
                device: Some(0),
                uuid: None,
            },
            GamepadCodeBinding {
                code_u32: 0xFF,
                device: None,
                uuid: Some([
                    0x00, 0x11, 0x22, 0x33, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x00, 0x11, 0x22,
                    0x33, 0x44, 0x55,
                ]),
            },
        ];
        for binding in cases {
            let token = gamepad_code_binding_to_token(binding);
            assert_eq!(parse_gamepad_code_binding(&token), Some(binding));
        }
    }

    #[test]
    fn gamepad_code_bindings_format_canonical_tokens() {
        let cases = [
            (
                GamepadCodeBinding {
                    code_u32: 0,
                    device: None,
                    uuid: None,
                },
                "PadCode[0x00000000]",
            ),
            (
                GamepadCodeBinding {
                    code_u32: u32::MAX,
                    device: Some(0),
                    uuid: None,
                },
                "PadCode[0xFFFFFFFF]@0",
            ),
            (
                GamepadCodeBinding {
                    code_u32: 0xDEAD_BEEF,
                    device: Some(123),
                    uuid: Some([0xAB; 16]),
                },
                "PadCode[0xDEADBEEF]@123#ABABABABABABABABABABABABABABABAB",
            ),
            (
                GamepadCodeBinding {
                    code_u32: 42,
                    device: None,
                    uuid: Some([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]),
                },
                "PadCode[0x0000002A]#000102030405060708090A0B0C0D0E0F",
            ),
        ];
        for (binding, expected) in cases {
            assert_eq!(gamepad_code_binding_to_token(binding), expected);
        }
    }

    #[test]
    fn gameplay_arrow_and_menu_aliases_match() {
        assert_eq!(ALL_VIRTUAL_ACTIONS.len(), VirtualAction::COUNT);
        assert!(VirtualAction::p1_left.is_gameplay_arrow());
        assert!(!VirtualAction::p1_start.is_gameplay_arrow());
        assert_eq!(VirtualAction::from_ix(0), Some(VirtualAction::p1_up));
        assert_eq!(VirtualAction::from_ix(VirtualAction::COUNT), None);
        assert_eq!(VirtualAction::system_slow_down.ix(), 27);
        assert!(VirtualAction::system_fast_forward.is_system());
        assert!(VirtualAction::system_slow_down.is_system());
        assert!(!VirtualAction::p2_restart.is_system());
        assert_eq!(
            VirtualAction::from_ix(VirtualAction::system_fast_forward.ix()),
            Some(VirtualAction::system_fast_forward)
        );
        assert_eq!(
            VirtualAction::p1_left.bit(),
            1 << VirtualAction::p1_left.ix()
        );
        assert_eq!(
            VirtualAction::p2_right.secondary_menu(),
            Some(VirtualAction::p2_menu_right)
        );
        assert_eq!(
            VirtualAction::p2_menu_right.primary_from_menu_alias(),
            Some(VirtualAction::p2_right)
        );
        assert_eq!(VirtualAction::p2_start.secondary_menu(), None);
        assert_eq!(VirtualAction::p2_start.primary_from_menu_alias(), None);
        assert_eq!(
            secondary_menu_mask(VirtualAction::p1_left.bit() | VirtualAction::p2_right.bit()),
            VirtualAction::p1_menu_left.bit() | VirtualAction::p2_menu_right.bit()
        );
    }

    #[test]
    fn virtual_actions_round_trip_through_ini_names() {
        for action in ALL_VIRTUAL_ACTIONS {
            let key = action_to_ini_key(action);
            assert_eq!(action_from_ini_key(key), Some(action));
            assert_eq!(action_from_ini_key(&key.to_ascii_uppercase()), Some(action));
        }
        assert_eq!(action_from_ini_key("p1_coin"), Some(VirtualAction::p1_coin));
        for invalid in ["", "P1_Menu_Up", "é", "System_FastForward_extra"] {
            assert_eq!(action_from_ini_key(invalid), None, "input: {invalid:?}");
        }
    }

    #[test]
    fn gameplay_actions_map_to_stable_lanes() {
        assert_eq!(lane_from_action(VirtualAction::p1_left), Some(Lane::Left));
        assert_eq!(lane_from_action(VirtualAction::p1_down), Some(Lane::Down));
        assert_eq!(lane_from_action(VirtualAction::p1_up), Some(Lane::Up));
        assert_eq!(lane_from_action(VirtualAction::p1_right), Some(Lane::Right));
        assert_eq!(lane_from_action(VirtualAction::p2_left), Some(Lane::P2Left));
        assert_eq!(lane_from_action(VirtualAction::p2_down), Some(Lane::P2Down));
        assert_eq!(lane_from_action(VirtualAction::p2_up), Some(Lane::P2Up));
        assert_eq!(
            lane_from_action(VirtualAction::p2_right),
            Some(Lane::P2Right)
        );
        assert_eq!(lane_from_action(VirtualAction::p1_center), Some(Lane::Col8));
        assert_eq!(lane_from_action(VirtualAction::p2_center), Some(Lane::Col9));
        assert_eq!(lane_from_action(VirtualAction::p1_start), None);
    }

    #[test]
    fn gameplay_columns_map_to_stable_lanes() {
        assert_eq!(lane_from_column(0), Some(Lane::Left));
        assert_eq!(lane_from_column(1), Some(Lane::Down));
        assert_eq!(lane_from_column(2), Some(Lane::Up));
        assert_eq!(lane_from_column(3), Some(Lane::Right));
        assert_eq!(lane_from_column(4), Some(Lane::P2Left));
        assert_eq!(lane_from_column(5), Some(Lane::P2Down));
        assert_eq!(lane_from_column(6), Some(Lane::P2Up));
        assert_eq!(lane_from_column(7), Some(Lane::P2Right));
        assert_eq!(lane_from_column(8), Some(Lane::Col8));
        assert_eq!(lane_from_column(9), Some(Lane::Col9));
        // Routine's second field occupies the columns after the pads' own.
        assert_eq!(lane_from_column(10), Some(Lane::Col10));
        assert_eq!(lane_from_column(19), Some(Lane::Col19));
        assert_eq!(lane_from_column(20), None);
    }

    #[test]
    fn gameplay_actions_map_to_pad_dirs() {
        assert_eq!(
            pad_dir_from_action(VirtualAction::p1_left),
            Some(PadDir::Left)
        );
        assert_eq!(
            pad_dir_from_action(VirtualAction::p2_left),
            Some(PadDir::Left)
        );
        assert_eq!(
            pad_dir_from_action(VirtualAction::p1_right),
            Some(PadDir::Right)
        );
        assert_eq!(
            pad_dir_from_action(VirtualAction::p2_right),
            Some(PadDir::Right)
        );
        assert_eq!(pad_dir_from_action(VirtualAction::p1_up), Some(PadDir::Up));
        assert_eq!(pad_dir_from_action(VirtualAction::p2_up), Some(PadDir::Up));
        assert_eq!(
            pad_dir_from_action(VirtualAction::p1_down),
            Some(PadDir::Down)
        );
        assert_eq!(
            pad_dir_from_action(VirtualAction::p2_down),
            Some(PadDir::Down)
        );
        assert_eq!(pad_dir_from_action(VirtualAction::p1_start), None);
        assert_eq!(pad_dir_from_action(VirtualAction::p1_menu_left), None);
    }

    #[test]
    fn normalized_actions_emit_menu_aliases_like_engine_input() {
        assert_eq!(
            normalized(VirtualAction::p1_left.bit(), true),
            vec![(VirtualAction::p1_left, true)]
        );
        assert_eq!(
            normalized(
                VirtualAction::p1_left.bit() | VirtualAction::p1_menu_left.bit(),
                true,
            ),
            vec![(VirtualAction::p1_left, true)]
        );
        assert_eq!(
            normalized(VirtualAction::p1_left.bit(), false),
            vec![
                (VirtualAction::p1_left, false),
                (VirtualAction::p1_menu_left, false),
            ]
        );
    }

    #[test]
    fn pump_panels_map_to_itgmania_menu_actions() {
        use super::{GameFlag, menu_action};
        assert_eq!(
            menu_action(VirtualAction::p1_down, GameFlag::Pump, false),
            VirtualAction::p1_menu_up,
        );
        assert_eq!(
            menu_action(VirtualAction::p1_up, GameFlag::Pump, false),
            VirtualAction::p1_menu_down,
        );
        assert_eq!(
            menu_action(VirtualAction::p1_center, GameFlag::Pump, false),
            VirtualAction::p1_start,
        );
        assert_eq!(
            menu_action(VirtualAction::p2_center, GameFlag::Pump, true),
            VirtualAction::p2_center,
        );
        assert_eq!(
            menu_action(VirtualAction::p1_center, GameFlag::Dance, false),
            VirtualAction::p1_center,
        );
    }
}
