use super::{
    ActiveSlot, DANCE_MAPPING_ROWS, NAV_INITIAL_HOLD_DELAY, NAV_REPEAT_SCROLL_INTERVAL,
    NavDirection, PUMP_MAPPING_ROWS, begin_capture, handle_input, handle_raw_key_event,
    handle_raw_pad_event, init as init_with_runtime, invalid_capture_key,
    keymap_raw_nav_action, mapping_label, mapping_row_count, repeat_navigation, row_actions,
};
use crate::effects::{
    SimplyLoveConfigRequest, SimplyLoveEffect, SimplyLoveMappingsConfigRequest,
    SimplyLoveRuntimeRequest,
};
use crate::screens::Screen;
use crate::views::MappingsRuntimeView;
use deadlib_platform::input::KeyCode;
use deadlib_platform::input::RawKeyboardEvent;
use deadlib_platform::input::{PadCode, PadEvent, PadId};
use deadsync_config::theme::GameFlag;
use deadsync_core::input::InputSource;
use deadsync_input::{InputBinding, InputEvent, Keymap, VirtualAction};
use deadsync_theme::AudioRequest;
use std::time::{Duration, Instant};

fn init() -> super::State {
    init_with_runtime(MappingsRuntimeView::default())
}

fn input_event(action: VirtualAction, pressed: bool, source: InputSource) -> InputEvent {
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

fn raw_key(code: KeyCode, pressed: bool, timestamp: Instant) -> RawKeyboardEvent {
    RawKeyboardEvent {
        code,
        pressed,
        repeat: false,
        timestamp,
        host_nanos: 0,
    }
}

fn assert_sfx(effect: &SimplyLoveEffect, expected_path: &str) {
    assert!(matches!(
        effect,
        SimplyLoveEffect::Runtime(SimplyLoveRuntimeRequest::Audio(
            AudioRequest::PlaySfx(path)
        )) if *path == expected_path
    ));
}

#[test]
fn capture_allows_default_menu_keys() {
    assert!(!invalid_capture_key(KeyCode::ArrowLeft));
    assert!(!invalid_capture_key(KeyCode::ArrowRight));
    assert!(!invalid_capture_key(KeyCode::ArrowUp));
    assert!(!invalid_capture_key(KeyCode::ArrowDown));
    assert!(!invalid_capture_key(KeyCode::Enter));
    assert!(!invalid_capture_key(KeyCode::Escape));
    assert!(!invalid_capture_key(KeyCode::NumpadEnter));
}

#[test]
fn capture_rejects_function_keys() {
    assert!(invalid_capture_key(KeyCode::F1));
    assert!(invalid_capture_key(KeyCode::F12));
}

#[test]
fn pump_exposes_five_bindable_panel_rows() {
    assert_eq!(mapping_row_count(GameFlag::Pump), PUMP_MAPPING_ROWS);
    let labels: Vec<_> = (12..PUMP_MAPPING_ROWS)
        .map(|row| mapping_label(GameFlag::Pump, row))
        .collect();
    assert_eq!(
        labels,
        ["UpLeft", "UpRight", "Center", "DownLeft", "DownRight"]
    );
    assert!((12..PUMP_MAPPING_ROWS).all(|row| {
        let (p1, p2) = row_actions(GameFlag::Pump, row);
        p1.is_some() && p2.is_some()
    }));
}

#[test]
fn p2_gamepad_can_navigate_and_begin_capture() {
    let mut state = init();

    let move_effect = handle_input(
        &mut state,
        &input_event(VirtualAction::p2_down, true, InputSource::Gamepad),
    );
    assert_eq!(state.selected_row, 1);
    assert_sfx(&move_effect, "assets/sounds/change.ogg");

    let slot_effect = handle_input(
        &mut state,
        &input_event(VirtualAction::p2_right, true, InputSource::Gamepad),
    );
    assert_eq!(state.active_slot, ActiveSlot::P1Secondary);
    assert_sfx(&slot_effect, "assets/sounds/change_value.ogg");

    let capture_effect = handle_input(
        &mut state,
        &input_event(VirtualAction::p2_start, true, InputSource::Gamepad),
    );
    assert!(state.capture_active);
    assert_eq!(state.capture_row, Some(1));
    assert_eq!(state.capture_slot, Some(ActiveSlot::P1Secondary));
    assert_sfx(&capture_effect, "assets/sounds/change_value.ogg");
}

#[test]
fn exit_sfx_precedes_navigation() {
    let mut state = init();
    state.selected_row = DANCE_MAPPING_ROWS;

    let effect =
        handle_raw_key_event(&mut state, &raw_key(KeyCode::Enter, true, Instant::now()));
    let SimplyLoveEffect::Batch(effects) = effect else {
        panic!("expected ordered SFX and navigation effects");
    };
    assert_eq!(effects.len(), 2);
    assert_sfx(&effects[0], "assets/sounds/start.ogg");
    assert!(matches!(
        effects[1],
        SimplyLoveEffect::Navigate(Screen::Options)
    ));
}

#[test]
fn held_navigation_emits_one_sfx_per_repeat_interval() {
    let mut state = init();
    let started = Instant::now();
    state.nav_key_held_direction = Some(NavDirection::Down);
    state.nav_key_held_since = Some(started);
    state.nav_key_last_scrolled_at = Some(started);

    let initial_boundary = repeat_navigation(&mut state, started + NAV_INITIAL_HOLD_DELAY);
    assert_eq!(state.selected_row, 0);
    assert!(matches!(initial_boundary, SimplyLoveEffect::None));

    let first_at = started + NAV_INITIAL_HOLD_DELAY + Duration::from_millis(1);
    let first = repeat_navigation(&mut state, first_at);
    assert_eq!(state.selected_row, 1);
    assert_sfx(&first, "assets/sounds/change.ogg");

    let before_repeat = repeat_navigation(
        &mut state,
        first_at + NAV_REPEAT_SCROLL_INTERVAL - Duration::from_millis(1),
    );
    assert_eq!(state.selected_row, 1);
    assert!(matches!(before_repeat, SimplyLoveEffect::None));

    let second = repeat_navigation(&mut state, first_at + NAV_REPEAT_SCROLL_INTERVAL);
    assert_eq!(state.selected_row, 2);
    assert_sfx(&second, "assets/sounds/change.ogg");
}

#[test]
fn capture_ignores_keyboard_arming_key_until_release() {
    let mut state = init();
    let t0 = Instant::now();

    handle_raw_key_event(&mut state, &raw_key(KeyCode::Enter, true, t0));
    assert!(state.capture_active);
    assert_eq!(state.capture_keyboard_arming_key, Some(KeyCode::Enter));

    handle_raw_key_event(
        &mut state,
        &raw_key(KeyCode::Enter, true, t0 + Duration::from_millis(1)),
    );
    assert!(state.capture_active);
    assert_eq!(state.capture_keyboard_arming_key, Some(KeyCode::Enter));

    handle_raw_key_event(
        &mut state,
        &raw_key(KeyCode::Enter, false, t0 + Duration::from_millis(2)),
    );
    assert!(state.capture_active);
    assert_eq!(state.capture_keyboard_arming_key, None);

    handle_raw_key_event(
        &mut state,
        &raw_key(KeyCode::Enter, true, t0 + Duration::from_millis(3)),
    );
    assert!(state.capture_active);
}

#[test]
fn keyboard_capture_updates_view_before_requesting_shell_persistence() {
    let mut state = init();
    let t0 = Instant::now();
    begin_capture(&mut state, t0);

    let effect = handle_raw_key_event(
        &mut state,
        &raw_key(KeyCode::KeyQ, true, t0 + Duration::from_millis(250)),
    );

    assert_eq!(
        state
            .runtime
            .keymap
            .binding_at(VirtualAction::p1_menu_left, 0),
        Some(InputBinding::Key(KeyCode::KeyQ))
    );
    let SimplyLoveEffect::Batch(effects) = effect else {
        panic!("expected sound followed by a mappings persistence request");
    };
    assert_sfx(&effects[0], "assets/sounds/change_value.ogg");
    assert!(matches!(
        effects[1],
        SimplyLoveEffect::Runtime(SimplyLoveRuntimeRequest::Config(
            SimplyLoveConfigRequest::Mappings(SimplyLoveMappingsConfigRequest::BindKeyboard {
                action: VirtualAction::p1_menu_left,
                index: 1,
                code: KeyCode::KeyQ,
            })
        ))
    ));
}

#[test]
fn clearing_required_binding_disables_local_dedicated_navigation() {
    let mut runtime = MappingsRuntimeView::default();
    runtime.keymap.bind(
        VirtualAction::p1_menu_left,
        &[InputBinding::Key(KeyCode::KeyQ)],
    );
    runtime.keymap.bind(
        VirtualAction::p1_menu_right,
        &[InputBinding::Key(KeyCode::KeyE)],
    );
    runtime.dedicated_three_key_nav = true;
    let mut state = init_with_runtime(runtime);

    let effect =
        handle_raw_key_event(&mut state, &raw_key(KeyCode::Delete, true, Instant::now()));

    assert!(!state.runtime.dedicated_three_key_nav);
    assert_eq!(
        state
            .runtime
            .keymap
            .binding_at(VirtualAction::p1_menu_left, 0),
        None
    );
    assert!(matches!(
        effect,
        SimplyLoveEffect::Batch(ref effects)
            if matches!(
                effects.get(1),
                Some(SimplyLoveEffect::Runtime(SimplyLoveRuntimeRequest::Config(
                    SimplyLoveConfigRequest::Mappings(
                        SimplyLoveMappingsConfigRequest::Clear {
                            action: VirtualAction::p1_menu_left,
                            index: 1,
                        }
                    )
                )))
            )
    ));
}

#[test]
fn raw_pad_capture_consumes_press_and_requests_shell_persistence() {
    let mut state = init();
    let t0 = Instant::now();
    state.selected_row = 8;
    begin_capture(&mut state, t0);

    let event = PadEvent::RawButton {
        id: PadId(0),
        timestamp: t0 + Duration::from_millis(250),
        host_nanos: 7,
        code: PadCode(9),
        uuid: [1; 16],
        value: 1.0,
        pressed: true,
    };

    let (consumed, effect) = handle_raw_pad_event(&mut state, &event);
    assert!(consumed);
    assert_eq!(
        state.runtime.keymap.binding_at(VirtualAction::p1_coin, 1),
        Some(InputBinding::GamepadCode(
            deadsync_input::GamepadCodeBinding {
                code_u32: 9,
                device: Some(0),
                uuid: None,
            }
        ))
    );
    let SimplyLoveEffect::Batch(effects) = effect else {
        panic!("expected sound followed by a mappings persistence request");
    };
    assert_sfx(&effects[0], "assets/sounds/change_value.ogg");
    assert!(matches!(
        effects[1],
        SimplyLoveEffect::Runtime(SimplyLoveRuntimeRequest::Config(
            SimplyLoveConfigRequest::Mappings(SimplyLoveMappingsConfigRequest::BindGamepad {
                action: VirtualAction::p1_coin,
                index: 1,
                binding: InputBinding::GamepadCode(deadsync_input::GamepadCodeBinding {
                    code_u32: 9,
                    device: Some(0),
                    uuid: None,
                }),
            })
        ))
    ));
    assert!(!state.capture_active);
}

#[test]
fn keymap_raw_nav_action_detects_p2_keyboard_bindings() {
    let mut keymap = Keymap::default();
    keymap.bind(
        VirtualAction::p2_down,
        &[InputBinding::Key(KeyCode::Numpad2)],
    );
    keymap.bind(
        VirtualAction::p2_start,
        &[InputBinding::Key(KeyCode::NumpadEnter)],
    );

    let down = RawKeyboardEvent {
        code: KeyCode::Numpad2,
        pressed: true,
        repeat: false,
        timestamp: Instant::now(),
        host_nanos: 0,
    };
    let start = RawKeyboardEvent {
        code: KeyCode::NumpadEnter,
        pressed: true,
        repeat: false,
        timestamp: Instant::now(),
        host_nanos: 0,
    };

    assert_eq!(
        keymap_raw_nav_action(&keymap, &down),
        Some(VirtualAction::p2_down)
    );
    assert_eq!(
        keymap_raw_nav_action(&keymap, &start),
        Some(VirtualAction::p2_start)
    );
}
