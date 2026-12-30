use super::*;

fn test_pack(id: u64, name: &str, substyle: Option<&str>) -> PackInfo {
    PackInfo::new(
        id,
        name.to_string(),
        10,
        1_000,
        None,
        None,
        substyle.map(str::to_string),
        None,
    )
}

fn test_snapshot(packs: Vec<PackInfo>) -> Snapshot {
    Snapshot {
        phase: CatalogPhase::Ready,
        catalog: Arc::from(packs),
        revision: 1,
        message: None,
        installs: Vec::new(),
    }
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

fn test_overlay_data() -> DownloadPacksOverlayData {
    DownloadPacksOverlayData {
        query: String::new(),
        results: Vec::new(),
        search_scratch: CatalogSearchScratch::default(),
        selected: 0,
        substyles: vec![SubstyleButton {
            key: SubstyleKey::All,
            count: 0,
        }],
        selected_substyle: 0,
        catalog_revision: 0,
        blink_t: 0.0,
        nav_hold: None,
        tab_held: false,
        confirm: None,
        local_message: None,
        installed_names: HashSet::new(),
        presentation_revision: 0,
        presentation: RefCell::new(None),
    }
}

#[test]
fn byte_sizes_stay_readable_across_pack_scales() {
    assert_eq!(format_bytes(999), "999 B");
    assert_eq!(format_bytes(1_048_576), "1.0 MiB");
    assert_eq!(format_bytes(3_221_225_472), "3.00 GiB");
}

#[test]
fn installed_name_comparison_ignores_punctuation_and_case() {
    assert_eq!(
        canonical_pack_name("DDRMAX 2: Oni Edits"),
        canonical_pack_name("ddrmax-2 oni edits")
    );
}

#[test]
fn installed_name_comparison_recognizes_sanitized_destinations() {
    let pack = PackInfo::new(
        42,
        "CON: Arcade Pack".to_string(),
        1,
        1024,
        None,
        None,
        None,
        None,
    );
    let installed = deadsync_online::stepmaniaonline::sanitize_pack_name(&pack.name, pack.id);
    let installed_names = HashSet::from([canonical_pack_name(&installed)]);
    assert!(pack_is_installed(
        &pack,
        &Snapshot::default(),
        &installed_names
    ));
}

#[test]
fn selection_pages_without_running_past_results() {
    let mut data = test_overlay_data();
    data.results = (0..20).collect();
    data.selected = 18;
    assert_eq!(page_selection(&mut data, 1), InputOutcome::Changed);
    assert_eq!(data.selected, 19);
    assert_eq!(page_selection(&mut data, 1), InputOutcome::None);
    assert_eq!(page_selection(&mut data, -1), InputOutcome::Changed);
    assert_eq!(data.selected, 12);
}

#[test]
fn substyle_buttons_are_stable_and_include_uncategorized() {
    let snapshot = test_snapshot(vec![
        test_pack(1, "Technical", Some("technical")),
        test_pack(2, "Stamina A", Some("stamina")),
        test_pack(3, "Unsorted", None),
        test_pack(4, "Stamina B", Some(" STAMINA ")),
    ]);
    let mut data = test_overlay_data();
    rebuild_substyles(&mut data, &snapshot, None);
    let keys: Vec<_> = data
        .substyles
        .iter()
        .map(|button| button.key.clone())
        .collect();
    assert_eq!(
        keys,
        vec![
            SubstyleKey::All,
            SubstyleKey::Named("stamina".to_string()),
            SubstyleKey::Named("technical".to_string()),
            SubstyleKey::Uncategorized,
        ]
    );
    assert_eq!(
        data.substyles
            .iter()
            .map(|button| button.count)
            .collect::<Vec<_>>(),
        vec![4, 2, 1, 1]
    );
}

#[test]
fn search_and_substyle_filters_intersect() {
    let snapshot = test_snapshot(vec![
        test_pack(1, "Alpha Stamina", Some("stamina")),
        test_pack(2, "Alpha Technical", Some("technical")),
        test_pack(3, "Alpha Classics", None),
    ]);
    let mut data = test_overlay_data();
    data.query = "alpha".to_string();
    rebuild_substyles(&mut data, &snapshot, None);
    data.selected_substyle = data
        .substyles
        .iter()
        .position(|button| button.key == SubstyleKey::Named("stamina".to_string()))
        .expect("stamina filter exists");
    rebuild_results(&mut data, &snapshot, None);
    assert_eq!(data.results, vec![0]);
}

#[test]
fn substyle_navigation_wraps() {
    let snapshot = test_snapshot(vec![
        test_pack(1, "Technical", Some("technical")),
        test_pack(2, "Unsorted", None),
    ]);
    let mut data = test_overlay_data();
    rebuild_substyles(&mut data, &snapshot, None);
    rebuild_results(&mut data, &snapshot, None);
    assert_eq!(
        move_substyle(&mut data, &snapshot, -1),
        InputOutcome::Changed
    );
    assert_eq!(active_substyle(&data), Some(&SubstyleKey::Uncategorized));
}

#[test]
fn held_navigation_matches_srpg_timing_and_tab_turbo() {
    let mut state = DownloadPacksOverlayState::Visible(Box::new(test_overlay_data()));
    let DownloadPacksOverlayState::Visible(data) = &mut state else {
        unreachable!();
    };
    data.results = (0..4).collect();
    start_nav_hold(&mut state, 1);
    assert_eq!(repeat_nav_hold(&mut state, 0.374), InputOutcome::None);
    assert_eq!(repeat_nav_hold(&mut state, 0.002), InputOutcome::Changed);
    assert_eq!(repeat_nav_hold(&mut state, 0.124), InputOutcome::None);
    assert_eq!(repeat_nav_hold(&mut state, 0.002), InputOutcome::Changed);

    start_nav_hold(&mut state, 1);
    let DownloadPacksOverlayState::Visible(data) = &mut state else {
        unreachable!();
    };
    data.tab_held = true;
    assert_eq!(repeat_nav_hold(&mut state, 0.094), InputOutcome::Changed);
    release_nav_hold(&mut state, 1);
    assert_eq!(repeat_nav_hold(&mut state, 1.0), InputOutcome::None);
}

#[test]
fn tab_acceleration_tracks_press_and_release() {
    let mut state = DownloadPacksOverlayState::Visible(Box::new(test_overlay_data()));
    assert_eq!(
        handle_raw_shortcut(&mut state, Some(&raw_key(KeyCode::Tab, true, false))),
        Some(InputOutcome::None)
    );
    let DownloadPacksOverlayState::Visible(data) = &state else {
        unreachable!();
    };
    assert!(data.tab_held);
    assert_eq!(
        handle_raw_shortcut(&mut state, Some(&raw_key(KeyCode::Tab, false, false))),
        Some(InputOutcome::None)
    );
    let DownloadPacksOverlayState::Visible(data) = state else {
        unreachable!();
    };
    assert!(!data.tab_held);
}

#[test]
fn three_key_navigation_moves_rows_and_toggles_confirmation() {
    let mut data = test_overlay_data();
    data.results = (0..3).collect();
    let mut state = DownloadPacksOverlayState::Visible(Box::new(data));
    assert_eq!(
        handle_three_key_input(
            &mut state,
            screen_input::ThreeKeyMenuAction::Next,
            &Snapshot::default(),
        ),
        InputOutcome::Changed
    );
    let DownloadPacksOverlayState::Visible(data) = &mut state else {
        unreachable!();
    };
    assert_eq!(data.selected, 1);
    data.confirm = Some(DownloadConfirm {
        pack_id: 7,
        name: "Test Pack".to_string(),
        size_bytes: 1024,
        choice: 0,
    });
    assert_eq!(
        handle_three_key_input(
            &mut state,
            screen_input::ThreeKeyMenuAction::Prev,
            &Snapshot::default(),
        ),
        InputOutcome::Changed
    );
    let DownloadPacksOverlayState::Visible(data) = state else {
        unreachable!();
    };
    assert_eq!(data.confirm.expect("confirmation remains open").choice, 1);
}

#[test]
fn query_input_is_bounded_and_ignores_controls() {
    let mut data = test_overlay_data();
    let text = format!("\n{}", "x".repeat(QUERY_MAX_CHARS + 20));
    assert!(add_query_text(&mut data, &Snapshot::default(), &text));
    assert_eq!(data.query.chars().count(), QUERY_MAX_CHARS);
    assert!(!data.query.contains('\n'));
}

#[test]
fn text_does_not_dismiss_download_confirmation() {
    let mut state = DownloadPacksOverlayState::Visible(Box::new(test_overlay_data()));
    let DownloadPacksOverlayState::Visible(data) = &mut state else {
        unreachable!();
    };
    data.confirm = Some(DownloadConfirm {
        pack_id: 7,
        name: "Test Pack".to_string(),
        size_bytes: 1024,
        choice: 0,
    });
    assert_eq!(
        handle_raw_input(&mut state, None, Some("x"), &Snapshot::default()),
        InputOutcome::None
    );
    let DownloadPacksOverlayState::Visible(data) = state else {
        unreachable!();
    };
    assert!(data.confirm.is_some());
    assert!(data.query.is_empty());
}

#[test]
fn held_enter_requires_a_fresh_press_to_confirm_download() {
    let snapshot = test_snapshot(vec![test_pack(7, "Test Pack", None)]);
    for code in [KeyCode::Enter, KeyCode::NumpadEnter] {
        let mut state = DownloadPacksOverlayState::Hidden;
        show_overlay(&mut state, &snapshot, &[]);
        assert_eq!(
            handle_raw_input(
                &mut state,
                Some(&raw_key(code, true, true)),
                None,
                &snapshot
            ),
            InputOutcome::None,
        );
        assert!(!overlay_confirming(&state));
        assert_eq!(
            handle_raw_input(
                &mut state,
                Some(&raw_key(code, true, false)),
                None,
                &snapshot
            ),
            InputOutcome::Activated,
        );
        assert!(overlay_confirming(&state));
        assert_eq!(
            handle_raw_input(
                &mut state,
                Some(&raw_key(code, true, true)),
                None,
                &snapshot
            ),
            InputOutcome::None,
            "one physical Enter press must not also confirm the download",
        );
        assert!(overlay_confirming(&state));
        assert_eq!(
            handle_raw_input(
                &mut state,
                Some(&raw_key(code, false, false)),
                None,
                &snapshot
            ),
            InputOutcome::None,
        );
        assert_eq!(
            handle_raw_input(
                &mut state,
                Some(&raw_key(code, true, false)),
                None,
                &snapshot
            ),
            InputOutcome::Download(7),
        );
    }
}

#[test]
fn backspace_repeat_edits_query() {
    let snapshot = test_snapshot(vec![]);
    let mut state = DownloadPacksOverlayState::Hidden;
    show_overlay(&mut state, &snapshot, &[]);
    handle_raw_input(&mut state, None, Some("abc"), &snapshot);
    for repeat in [false, true] {
        assert_eq!(
            handle_raw_input(
                &mut state,
                Some(&raw_key(KeyCode::Backspace, true, repeat)),
                None,
                &snapshot
            ),
            InputOutcome::Edited,
        );
    }
    let DownloadPacksOverlayState::Visible(data) = state else {
        panic!("overlay hidden")
    };
    assert_eq!(data.query, "a");
}

#[test]
fn f5_retries_only_the_selected_failed_download() {
    let mut snapshot = test_snapshot(vec![
        test_pack(7, "Failed Pack", None),
        test_pack(8, "Ready Pack", None),
    ]);
    snapshot.installs.push(InstallSnapshot {
        pack_id: 7,
        phase: InstallPhase::Error,
        downloaded_bytes: 512,
        total_bytes: 1_000,
        message: Some("timed out".to_string()),
    });
    let mut data = test_overlay_data();
    rebuild_results(&mut data, &snapshot, None);
    let mut state = DownloadPacksOverlayState::Visible(Box::new(data));

    assert_eq!(
        handle_raw_input(
            &mut state,
            Some(&raw_key(KeyCode::F5, true, false)),
            None,
            &snapshot,
        ),
        InputOutcome::Download(7)
    );

    let DownloadPacksOverlayState::Visible(data) = &mut state else {
        unreachable!();
    };
    data.selected = 1;
    assert_eq!(
        handle_raw_input(
            &mut state,
            Some(&raw_key(KeyCode::F5, true, false)),
            None,
            &snapshot,
        ),
        InputOutcome::None
    );
}
