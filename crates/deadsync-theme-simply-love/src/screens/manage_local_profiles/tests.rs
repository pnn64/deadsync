use super::*;
use deadsync_core::input::InputSource;

#[test]
fn name_entry_presentation_refreshes_after_edit() {
    let mut presentation = NameEntryPresentation::new("Alice");
    assert_eq!(presentation.text(0.0).as_ref(), "Alice_");
    assert_eq!(presentation.text(0.5).as_ref(), "Alice ");

    presentation.sync("Alicia");
    assert_eq!(presentation.text(0.0).as_ref(), "Alicia_");
    assert_eq!(presentation.text(0.5).as_ref(), "Alicia ");

    let full = "M".repeat(NAME_MAX_LEN);
    presentation.sync(&full);
    assert_eq!(presentation.text(0.0).as_ref(), full);
    assert_eq!(presentation.text(0.5).as_ref(), full);
}

#[test]
fn candidate_labels_follow_sorted_candidate_order() {
    let mut picker = ImportPickerState::new(vec![crate::SimplyLoveItgProfileCandidate {
        dir: std::path::PathBuf::from("zulu"),
        display_name: "Zulu".to_owned(),
        imported_as: None,
    }]);
    merge_import_candidates(
        &mut picker,
        vec![crate::SimplyLoveItgProfileCandidate {
            dir: std::path::PathBuf::from("alpha"),
            display_name: "Alpha".to_owned(),
            imported_as: None,
        }],
    );

    assert_eq!(picker.candidates[0].display_name, "Alpha");
    assert_eq!(picker.candidate_labels[0].as_ref(), "Alpha");
    assert_eq!(picker.candidates[1].display_name, "Zulu");
    assert_eq!(picker.candidate_labels[1].as_ref(), "Zulu");
}

#[test]
fn format_eta_uses_seconds_then_minutes() {
    assert_eq!(format_eta(0), "0s");
    assert_eq!(format_eta(9), "9s");
    assert_eq!(format_eta(59), "59s");
    assert_eq!(format_eta(60), "1m 00s");
    assert_eq!(format_eta(75), "1m 15s");
    assert_eq!(format_eta(605), "10m 05s");
}

#[test]
fn fmt_count_groups_thousands() {
    assert_eq!(fmt_count(0), "0");
    assert_eq!(fmt_count(7), "7");
    assert_eq!(fmt_count(42), "42");
    assert_eq!(fmt_count(999), "999");
    assert_eq!(fmt_count(1000), "1,000");
    assert_eq!(fmt_count(12345), "12,345");
    assert_eq!(fmt_count(1_234_567), "1,234,567");
}

fn input_event(action: VirtualAction, pressed: bool) -> InputEvent {
    let now = Instant::now();
    InputEvent {
        action,
        input_slot: 0,
        pressed,
        source: InputSource::Keyboard,
        timestamp: now,
        timestamp_host_nanos: 0,
        stored_at: now,
        emitted_at: now,
    }
}

fn press(state: &mut State, action: VirtualAction) -> ThemeEffect {
    handle_input(state, &input_event(action, true))
}

fn raw_key(code: KeyCode, pressed: bool, repeat: bool) -> RawKeyboardEvent {
    RawKeyboardEvent {
        code,
        pressed,
        repeat,
        timestamp: Instant::now(),
        host_nanos: 0,
    }
}

fn state_with_profile_row() -> State {
    let mut state = init(ManageLocalProfilesView::default());
    state.rows = vec![
        build_row(RowKind::CreateNew, None, None),
        build_row(
            RowKind::Profile {
                id: "test-profile".to_string(),
                display_name: "Test Profile".to_string(),
            },
            None,
            None,
        ),
        build_row(RowKind::Exit, None, None),
    ];
    state.selected = 0;
    state.prev_selected = 0;
    state
}

#[test]
fn name_entry_captures_printable_key_before_start_binding() {
    let mut state = state_with_profile_row();
    begin_name_entry_rename(&mut state, "test-profile", "Chanc");

    let result = handle_raw_key_event(&mut state, &raw_key(KeyCode::KeyE, true, false));
    assert!(result.consumed);
    assert!(matches!(result.effect, ThemeEffect::None));
    let release = handle_raw_key_event(&mut state, &raw_key(KeyCode::KeyE, false, false));
    assert!(!release.consumed);
    assert!(matches!(release.effect, ThemeEffect::None));
    if !result.consumed {
        let _ = press(&mut state, VirtualAction::p1_start);
    }
    let _ = handle_text(&mut state, "e");

    assert_eq!(
        state.name_entry.as_ref().map(|entry| entry.value.as_str()),
        Some("Chance")
    );
}

#[test]
fn name_entry_uses_physical_enter_escape_and_backspace() {
    let mut state = state_with_profile_row();
    begin_name_entry_rename(&mut state, "test-profile", "Chance");

    let result = handle_raw_key_event(&mut state, &raw_key(KeyCode::Backspace, true, false));
    assert!(result.consumed);
    assert!(matches!(result.effect, ThemeEffect::None));
    assert_eq!(
        state.name_entry.as_ref().map(|entry| entry.value.as_str()),
        Some("Chanc")
    );

    let result = handle_raw_key_event(&mut state, &raw_key(KeyCode::Enter, true, false));
    assert!(result.consumed);
    assert!(matches!(
        result.effect,
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::RenameLocalProfile {
                profile_id,
                display_name
            }
        )) if profile_id == "test-profile" && display_name == "Chanc"
    ));

    let result = handle_raw_key_event(&mut state, &raw_key(KeyCode::Escape, true, false));
    assert!(result.consumed);
    assert!(matches!(result.effect, ThemeEffect::None));
    assert!(state.name_entry.is_none());
}

fn profile_view(id: &str, display_name: &str) -> LocalProfileView {
    LocalProfileView {
        id: id.to_owned(),
        display_name: display_name.to_owned(),
    }
}

#[test]
fn init_uses_shell_prepared_catalog_and_defaults() {
    let state = init(ManageLocalProfilesView {
        profiles: vec![profile_view("alice", "Alice")],
        default_profile_ids: [Some("alice".to_owned()), None],
        dedicated_three_key_nav: false,
    });

    assert!(matches!(state.rows[0].kind, RowKind::CreateNew));
    assert!(matches!(state.rows[1].kind, RowKind::ImportItg));
    assert!(matches!(
        &state.rows[2].kind,
        RowKind::Profile { id, display_name } if id == "alice" && display_name == "Alice"
    ));
    assert!(matches!(state.rows[3].kind, RowKind::Exit));
    assert_eq!(state.rows[2].presentation.label.as_ref(), "Alice");
    assert!(state.rows[2].presentation.indicator.is_some());
    assert!(state.rows[2].presentation.help_title.contains("Alice"));
    assert!(state.rows[2].presentation.help_bullets.contains("alice"));
}

#[test]
fn profile_snapshot_rebuilds_assignment_presentation() {
    let mut state = init(ManageLocalProfilesView {
        profiles: vec![profile_view("alice", "Alice")],
        default_profile_ids: [None, None],
        dedicated_three_key_nav: false,
    });
    assert!(state.rows[2].presentation.indicator.is_none());

    sync_runtime_view(
        &mut state,
        ManageLocalProfilesView {
            profiles: vec![profile_view("alice", "Alice")],
            default_profile_ids: [None, Some("alice".to_owned())],
            dedicated_three_key_nav: false,
        },
    );

    assert_eq!(
        state.rows[2].presentation.indicator.as_deref(),
        Some(tr("Profiles", "P2Assigned").as_ref())
    );
    assert!(state.rows[2].presentation.help_bullets.contains("alice"));
}

#[test]
fn update_drains_ordered_effects_and_retains_queue_storage() {
    let mut state = init(ManageLocalProfilesView::default());
    state
        .pending_effects
        .push(ThemeEffect::Navigate(Screen::Menu));
    state.pending_effects.push(ThemeEffect::Exit);
    let pending_capacity = state.pending_effects.capacity();
    let mut effects = Vec::with_capacity(2);

    update(&mut state, 0.0, &mut effects);

    assert!(matches!(
        effects.as_slice(),
        [ThemeEffect::Navigate(Screen::Menu), ThemeEffect::Exit]
    ));
    assert!(state.pending_effects.is_empty());
    assert_eq!(state.pending_effects.capacity(), pending_capacity);
}

#[test]
fn create_request_waits_for_shell_result_then_selects_profile() {
    let mut state = init(ManageLocalProfilesView::default());
    state.name_entry = Some(NameEntryState {
        mode: NameEntryMode::Create,
        value: "Alice".to_owned(),
        presentation: NameEntryPresentation::new("Alice"),
        error: None,
        blink_t: 0.0,
    });

    assert!(matches!(
        confirm_name_entry(&mut state),
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::CreateLocalProfile { display_name }
        )) if display_name == "Alice"
    ));
    assert!(state.name_entry.is_some());

    apply_local_profile_event(
        &mut state,
        crate::SimplyLoveLocalProfileEvent::Created {
            result: Ok("alice".to_owned()),
            view: ManageLocalProfilesView {
                profiles: vec![profile_view("alice", "Alice")],
                default_profile_ids: [Some("alice".to_owned()), None],
                dedicated_three_key_nav: false,
            },
        },
    );

    assert!(state.name_entry.is_none());
    assert_eq!(state.selected, 2);
    let mut effects = Vec::new();
    update(&mut state, 0.0, &mut effects);
    assert!(matches!(
        effects.as_slice(),
        [ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx(path)
        ))] if *path == "assets/sounds/start.ogg"
    ));
}

#[test]
fn failed_delete_keeps_confirmation_and_sets_error() {
    let mut state = state_with_profile_row();
    begin_delete_confirm(&mut state, "test-profile", "Test Profile");

    apply_local_profile_event(
        &mut state,
        crate::SimplyLoveLocalProfileEvent::Deleted {
            result: Err(()),
            view: ManageLocalProfilesView::default(),
        },
    );

    assert!(
        state
            .delete_confirm
            .as_ref()
            .is_some_and(|confirm| confirm.error.is_some())
    );
    assert!(matches!(
        state.rows[1].kind,
        RowKind::Profile { ref id, .. } if id == "test-profile"
    ));
}

#[test]
fn p2_can_navigate_profile_list() {
    let mut state = state_with_profile_row();

    press(&mut state, VirtualAction::p2_down);
    assert_eq!(state.selected, 1);

    press(&mut state, VirtualAction::p2_down);
    assert_eq!(state.selected, 2);

    let ThemeEffect::Batch(effects) = press(&mut state, VirtualAction::p2_start) else {
        panic!("expected audio and navigation batch");
    };
    assert!(matches!(
        &effects[0],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx(path)
        )) if *path == "assets/sounds/start.ogg"
    ));
    assert!(matches!(effects[1], ThemeEffect::Navigate(Screen::Options)));
}

#[test]
fn profile_list_up_and_down_emit_one_change_sfx() {
    let mut state = state_with_profile_row();
    let mut effects = Vec::new();

    for (action, selected) in [(VirtualAction::p1_down, 1), (VirtualAction::p1_up, 0)] {
        press(&mut state, action);
        assert_eq!(state.selected, selected);
        update(&mut state, 0.0, &mut effects);
        assert!(matches!(
            effects.as_slice(),
            [ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
                deadsync_theme::AudioRequest::PlaySfx(path)
            ))] if *path == "assets/sounds/change.ogg"
        ));
        effects.clear();
        update(&mut state, 0.0, &mut effects);
        assert!(effects.is_empty());
    }
}

#[test]
fn profile_list_accepts_left_right_navigation_aliases() {
    for action in [
        VirtualAction::p1_left,
        VirtualAction::p1_menu_left,
        VirtualAction::p2_left,
        VirtualAction::p2_menu_left,
    ] {
        let mut state = state_with_profile_row();
        state.selected = 1;
        state.prev_selected = 1;
        press(&mut state, action);
        assert_eq!(state.selected, 0, "{action:?} should move up");
    }

    for action in [
        VirtualAction::p1_right,
        VirtualAction::p1_menu_right,
        VirtualAction::p2_right,
        VirtualAction::p2_menu_right,
    ] {
        let mut state = state_with_profile_row();
        state.selected = 1;
        state.prev_selected = 1;
        press(&mut state, action);
        assert_eq!(state.selected, 2, "{action:?} should move down");
    }
}

#[test]
fn p2_can_navigate_profile_action_menu() {
    let mut state = state_with_profile_row();

    press(&mut state, VirtualAction::p2_down);
    press(&mut state, VirtualAction::p2_start);
    assert_eq!(
        state.profile_menu.as_ref().map(|m| m.selected_action),
        Some(0)
    );

    press(&mut state, VirtualAction::p2_down);
    assert_eq!(
        state.profile_menu.as_ref().map(|m| m.selected_action),
        Some(1)
    );

    press(&mut state, VirtualAction::p2_back);
    assert!(state.profile_menu.is_none());
}

#[test]
fn profile_action_menu_ends_with_working_go_back_row() {
    let mut state = state_with_profile_row();
    begin_profile_menu(&mut state, "test-profile", "Test Profile");
    state
        .profile_menu
        .as_mut()
        .expect("profile menu should be open")
        .selected_action = PROFILE_MENU_ACTIONS.len() - 1;

    assert_eq!(
        PROFILE_MENU_ACTIONS.last(),
        Some(&ProfileMenuAction::GoBack)
    );
    assert!(matches!(
        confirm_profile_menu(&mut state),
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx("assets/sounds/start.ogg")
        ))
    ));
    assert!(state.profile_menu.is_none());
}

#[test]
fn vertical_profile_submenus_accept_left_right_navigation_aliases() {
    let mut state = state_with_profile_row();
    begin_profile_menu(&mut state, "test-profile", "Test Profile");

    press(&mut state, VirtualAction::p1_menu_right);
    assert_eq!(
        state.profile_menu.as_ref().map(|menu| menu.selected_action),
        Some(1)
    );
    press(&mut state, VirtualAction::p2_left);
    assert_eq!(
        state.profile_menu.as_ref().map(|menu| menu.selected_action),
        Some(0)
    );

    state.profile_menu = None;
    state.import_picker = Some(ImportPickerState::new(vec![
        crate::SimplyLoveItgProfileCandidate {
            dir: std::path::PathBuf::from("itg-profile"),
            display_name: "ITG Profile".to_owned(),
            imported_as: None,
        },
    ]));

    press(&mut state, VirtualAction::p2_menu_right);
    assert_eq!(
        state.import_picker.as_ref().map(|picker| picker.selected),
        Some(1)
    );
    press(&mut state, VirtualAction::p1_left);
    assert_eq!(
        state.import_picker.as_ref().map(|picker| picker.selected),
        Some(0)
    );
}

#[test]
fn browse_requests_shell_picker_and_keeps_modal_open() {
    let mut state = init(ManageLocalProfilesView::default());
    state.import_picker = Some(ImportPickerState::new(Vec::new()));

    let effect = confirm_import_picker(&mut state);
    let ThemeEffect::Batch(effects) = effect else {
        panic!("expected batched picker effect");
    };
    assert_eq!(effects.len(), 2);
    assert!(matches!(
        &effects[0],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Audio(
            deadsync_theme::AudioRequest::PlaySfx(path)
        )) if *path == "assets/sounds/start.ogg"
    ));
    assert!(matches!(
        &effects[1],
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Profile(
            crate::SimplyLoveProfileRequest::BrowseItgProfiles { title }
        )) if !title.is_empty()
    ));
    assert!(state.import_picker.is_some());
    assert!(state.import_browse_pending);
    assert!(matches!(
        press(&mut state, VirtualAction::p1_back),
        ThemeEffect::None
    ));
    assert!(state.import_picker.is_some());

    apply_import_events(
        &mut state,
        vec![crate::SimplyLoveProfileImportEvent::BrowseCanceled],
    );
    assert!(!state.import_browse_pending);
}
