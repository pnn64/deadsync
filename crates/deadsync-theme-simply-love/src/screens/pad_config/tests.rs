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

include!("../pad_config_tare_tests.rs");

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
