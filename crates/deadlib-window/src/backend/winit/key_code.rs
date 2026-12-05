//! Temporary conversion boundary for the existing winit window event loop.
use deadlib_platform::input::KeyCode;

macro_rules! define_winit_bridge {
    ($($key:ident),+ $(,)?) => {
        /// Convert the physical key reported by the remaining winit window backend.
        #[inline]
        pub(super) const fn key_code_from_winit(code: ::winit::keyboard::KeyCode) -> Option<KeyCode> {
            match code {
                $(::winit::keyboard::KeyCode::$key => Some(KeyCode::$key),)+
                _ => None,
            }
        }

        #[cfg(test)]
        const WINIT_KEYS: &[::winit::keyboard::KeyCode] = &[$(::winit::keyboard::KeyCode::$key,)+];
    };
}

define_winit_bridge!(
    Backquote,
    Backslash,
    BracketLeft,
    BracketRight,
    Comma,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    Equal,
    IntlBackslash,
    IntlRo,
    IntlYen,
    KeyA,
    KeyB,
    KeyC,
    KeyD,
    KeyE,
    KeyF,
    KeyG,
    KeyH,
    KeyI,
    KeyJ,
    KeyK,
    KeyL,
    KeyM,
    KeyN,
    KeyO,
    KeyP,
    KeyQ,
    KeyR,
    KeyS,
    KeyT,
    KeyU,
    KeyV,
    KeyW,
    KeyX,
    KeyY,
    KeyZ,
    Minus,
    Period,
    Quote,
    Semicolon,
    Slash,
    AltLeft,
    AltRight,
    Backspace,
    CapsLock,
    ContextMenu,
    ControlLeft,
    ControlRight,
    Enter,
    SuperLeft,
    SuperRight,
    ShiftLeft,
    ShiftRight,
    Space,
    Tab,
    Convert,
    KanaMode,
    Lang1,
    Lang2,
    Lang3,
    Lang4,
    Lang5,
    NonConvert,
    Delete,
    End,
    Help,
    Home,
    Insert,
    PageDown,
    PageUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    NumLock,
    Numpad0,
    Numpad1,
    Numpad2,
    Numpad3,
    Numpad4,
    Numpad5,
    Numpad6,
    Numpad7,
    Numpad8,
    Numpad9,
    NumpadAdd,
    NumpadBackspace,
    NumpadClear,
    NumpadClearEntry,
    NumpadComma,
    NumpadDecimal,
    NumpadDivide,
    NumpadEnter,
    NumpadEqual,
    NumpadHash,
    NumpadMemoryAdd,
    NumpadMemoryClear,
    NumpadMemoryRecall,
    NumpadMemoryStore,
    NumpadMemorySubtract,
    NumpadMultiply,
    NumpadParenLeft,
    NumpadParenRight,
    NumpadStar,
    NumpadSubtract,
    Escape,
    Fn,
    FnLock,
    PrintScreen,
    ScrollLock,
    Pause,
    BrowserBack,
    BrowserFavorites,
    BrowserForward,
    BrowserHome,
    BrowserRefresh,
    BrowserSearch,
    BrowserStop,
    Eject,
    LaunchApp1,
    LaunchApp2,
    LaunchMail,
    MediaPlayPause,
    MediaSelect,
    MediaStop,
    MediaTrackNext,
    MediaTrackPrevious,
    Power,
    Sleep,
    AudioVolumeDown,
    AudioVolumeMute,
    AudioVolumeUp,
    WakeUp,
    Meta,
    Hyper,
    Turbo,
    Abort,
    Resume,
    Suspend,
    Again,
    Copy,
    Cut,
    Find,
    Open,
    Paste,
    Props,
    Select,
    Undo,
    Hiragana,
    Katakana,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    F21,
    F22,
    F23,
    F24,
    F25,
    F26,
    F27,
    F28,
    F29,
    F30,
    F31,
    F32,
    F33,
    F34,
    F35,
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_key_contract_keeps_winit_names_and_dense_indices() {
        assert_eq!(KeyCode::COUNT, 194);
        assert_eq!(std::mem::size_of::<KeyCode>(), 1);
        assert_eq!(std::mem::size_of::<Option<KeyCode>>(), 1);
        for (index, (&key, &old)) in KeyCode::ALL.iter().zip(WINIT_KEYS).enumerate() {
            assert_eq!(key as usize, index);
            assert_eq!(old as usize, index);
            assert_eq!(key_code_from_winit(old), Some(key));
            let name = format!("{old:?}");
            assert_eq!(format!("{key:?}"), name);
            assert_eq!(KeyCode::from_name(&name), Some(key));
        }
        assert_eq!(KeyCode::from_name("keya"), None);
        assert_eq!(KeyCode::from_name("Unknown"), None);
    }

    #[cfg(any(windows, target_os = "linux", target_os = "freebsd"))]
    #[test]
    fn native_scancodes_match_winit_for_every_u16_code() {
        use ::winit::keyboard::PhysicalKey;
        use ::winit::platform::scancode::PhysicalKeyExtScancode;

        for code in 0..=u16::MAX {
            let expected = match PhysicalKey::from_scancode(u32::from(code)) {
                PhysicalKey::Code(key) => key_code_from_winit(key),
                PhysicalKey::Unidentified(_) => None,
            };
            #[cfg(windows)]
            let actual = KeyCode::from_windows_scancode(code);
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            let actual = KeyCode::from_evdev_code(code);
            assert_eq!(actual, expected, "scancode {code:#06x}");
        }
    }
}
