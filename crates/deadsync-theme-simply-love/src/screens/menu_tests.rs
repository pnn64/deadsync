use super::*;
use deadsync_core::input::InputSource;
use std::time::Instant;

fn input(action: VirtualAction) -> InputEvent {
    let now = Instant::now();
    InputEvent {
        action,
        input_slot: 0,
        pressed: true,
        source: InputSource::Keyboard,
        timestamp: now,
        timestamp_host_nanos: 0,
        stored_at: now,
        emitted_at: now,
    }
}

fn approx(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1.0e-5,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn title_brand_uses_simply_love_smooth_fade() {
    approx(brand_exit_alpha(None), 1.0);
    approx(brand_exit_alpha(Some(0.0)), 1.0);
    approx(brand_exit_alpha(Some(BRAND_EXIT_DURATION * 0.5)), 0.5);
    approx(brand_exit_alpha(Some(BRAND_EXIT_DURATION)), 0.0);
}

#[test]
fn title_logo_shadow_collapses_linearly_during_exit() {
    approx(logo_shadow_exit_scale(None), 1.0);
    approx(logo_shadow_exit_scale(Some(0.0)), 1.0);
    approx(
        logo_shadow_exit_scale(Some(LOGO_SHADOW_EXIT_DURATION * 0.5)),
        0.5,
    );
    approx(logo_shadow_exit_scale(Some(LOGO_SHADOW_EXIT_DURATION)), 0.0);

    let state = init();
    let mut actors = Vec::new();
    push_actors(
        &mut actors,
        &state,
        None,
        1.0,
        None,
        Some(LOGO_SHADOW_EXIT_DURATION * 0.5),
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    let shadow_len = actors
        .iter()
        .find_map(|actor| match actor {
            Actor::Sprite {
                source, shadow_len, ..
            } if source.texture_key() == Some("logo.png") => Some(*shadow_len),
            _ => None,
        })
        .expect("expected ordinary title logo");
    approx(shadow_len[0], 0.375);
    approx(shadow_len[1], -0.375);
}

#[test]
fn christmas_hat_drops_on_entry_and_fades_with_title_brand() {
    let mut state = init();
    let policy = crate::views::SimplyLoveVisualPolicyView {
        holiday_cheer: true,
        ..Default::default()
    };
    let hat = |state: &State, policy, exit_elapsed| {
        let mut actors = Vec::new();
        push_actors(&mut actors, state, None, 1.0, None, exit_elapsed, policy);
        actors.iter().find_map(|actor| match actor {
            Actor::Sprite {
                source,
                offset,
                tint,
                rot_z_deg,
                ..
            } if source.texture_key() == Some(crate::holiday::HAT_TEXTURE) => {
                Some((*offset, *tint, *rot_z_deg))
            }
            _ => None,
        })
    };
    let (start, _, rotation) = hat(&state, policy, None).unwrap();
    approx(start[0], screen_center_x() + 130.0);
    approx(start[1], screen_center_y() - 318.0);
    approx(rotation, -15.0);
    let _ = update_attract::<()>(&mut state, HAT_DROP_DURATION);
    let (end, tint, _) = hat(&state, policy, None).unwrap();
    approx(end[1], LogoParams::default().top_margin - 8.0);
    approx(tint[3], 1.0);
    let (_, tint, _) = hat(&state, policy, Some(BRAND_EXIT_DURATION)).unwrap();
    approx(tint[3], 0.0);
    assert!(
        hat(&state, crate::views::SimplyLoveVisualPolicyView::default(), None).is_none()
    );
    reset_for_entry(&mut state);
    approx(hat(&state, policy, None).unwrap().0[1], start[1]);
}

#[test]
fn title_rows_use_arrow_cloud_zoom_for_every_machine_font() {
    let state = init();
    for machine_font in deadsync_config::theme::MACHINE_FONT_VARIANTS {
        let policy = crate::views::SimplyLoveVisualPolicyView {
            machine_font,
            ..Default::default()
        };
        let mut actors = Vec::new();
        push_actors(&mut actors, &state, None, 1.0, None, None, policy);
        let chrome = state.chrome_text.borrow();
        for (index, label) in chrome.options[..OPTION_COUNT].iter().enumerate() {
            let zoom = if index == 0 { 0.5 } else { 0.4 };
            assert!(
                actors.iter().any(|actor| matches!(
                    actor,
                    Actor::Text { content, font, scale, fit_height: None, .. }
                        if content.as_str() == label.as_ref()
                            && *font == machine_font_key(machine_font, FontRole::Bold)
                            && *scale == [zoom; 2]
                )),
                "{machine_font:?} {label} should use zoom {zoom}"
            );
        }
    }
}

#[test]
fn srpg10_title_rows_use_event_palette_and_reference_shadows() {
    let state = init();
    let visual_policy = crate::views::SimplyLoveVisualPolicyView {
        srpg10_tint: true,
        ..Default::default()
    };
    let mut actors = Vec::new();
    push_actors(&mut actors, &state, None, 1.0, None, None, visual_policy);

    let chrome = state.chrome_text.borrow();
    let text_style = |expected: &str| {
        actors
            .iter()
            .find_map(|actor| match actor {
                Actor::Text {
                    content,
                    color,
                    shadow_len,
                    ..
                } if content.as_ref() == expected => Some((*color, *shadow_len)),
                _ => None,
            })
            .expect("expected title text actor")
    };
    let (focused, focused_shadow) = text_style(chrome.options[0].as_ref());
    let (unfocused, unfocused_shadow) = text_style(chrome.options[1].as_ref());
    for (actual, expected) in focused
        .into_iter()
        .zip(color::srpg10_rgba(state.active_color_index))
    {
        approx(actual, expected);
    }
    assert_eq!(unfocused, [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(focused_shadow, [MENU_TEXT_SHADOW, -MENU_TEXT_SHADOW]);
    assert_eq!(unfocused_shadow, focused_shadow);

    let info = menu_info_text(&state, None);
    let (_, info_shadow) = text_style(info.as_ref());
    assert_eq!(info_shadow, [SRPG10_TEXT_SHADOW, -SRPG10_TEXT_SHADOW]);
}

#[test]
fn ecs15_title_logo_fits_wide_and_four_three_screens_without_game_arrows() {
    use deadlib_present::actors::SizeSpec;
    use deadlib_present::space::{Metrics, set_current_metrics};
    let previous = Metrics::centered(screen_width(), screen_height());
    let texture_key = crate::visual_styles::ECS15_TITLE_LOGO;
    deadlib_assets::register_texture_dims(texture_key, 3141, 953);
    let state = init();
    let policy = crate::views::SimplyLoveVisualPolicyView {
        background: crate::views::VisualBackgroundView::Ecs15,
        assets: &crate::visual_styles::ECS15_ASSETS,
        title_logo_texture_key: Some(texture_key),
        ..Default::default()
    };
    for width in [640.0, 854.0, 1120.0] {
        set_current_metrics(Metrics::centered(width, 480.0));
        let mut actors = Vec::new();
        push_actors(&mut actors, &state, None, 1.0, None, None, policy);
        let (size, scale) = actors
            .iter()
            .find_map(|actor| match actor {
                Actor::Sprite {
                    source,
                    size,
                    scale,
                    ..
                } if source.texture_key() == Some(texture_key) => Some((*size, *scale)),
                _ => None,
            })
            .expect("ECS15 title logo");
        let [SizeSpec::Px(w), SizeSpec::Px(h)] = size else {
            panic!("logo should have explicit dimensions");
        };
        // A zero size uses native texture dimensions with a separate scale.
        let w = if w == 0.0 { 3141.0 } else { w } * scale[0];
        let h = if h == 0.0 { 953.0 } else { h } * scale[1];
        assert!(w > 0.0 && h > 0.0);
        assert!(w <= width - 24.0 + 0.001);
        approx(w / h, 3141.0 / 953.0);
        assert!(!actors.iter().any(|actor| matches!(actor, Actor::Sprite { source, .. } if matches!(source.texture_key(), Some("dance.png" | "pump.png")))));
    }
    set_current_metrics(previous);
}

#[test]
fn title_info_refreshes_when_the_supplied_version_changes() {
    let mut state = init();
    for installed_version in ["0.1.0", "0.2.0"] {
        sync_runtime_view(
            &mut state,
            MainMenuRuntimeView {
                installed_version: Arc::from(installed_version),
                ..Default::default()
            },
        );
        assert!(menu_info_text(&state, None).contains(installed_version));
    }
}

#[test]
fn title_secondary_text_waits_then_fades_in_linearly() {
    approx(secondary_entry_alpha(None), 1.0);
    approx(secondary_entry_alpha(Some(0.0)), 0.0);
    approx(secondary_entry_alpha(Some(SECONDARY_ENTRY_DELAY)), 0.0);
    approx(
        secondary_entry_alpha(Some(
            SECONDARY_ENTRY_DURATION.mul_add(0.5, SECONDARY_ENTRY_DELAY),
        )),
        0.5,
    );
    approx(
        secondary_entry_alpha(Some(SECONDARY_ENTRY_DELAY + SECONDARY_ENTRY_DURATION)),
        1.0,
    );

    let state = init();
    let info = menu_info_text(&state, None);
    let groove = build_groovestats_text(MainMenuGrooveStatus::default())
        .expect("default GrooveStats pane")
        .main;
    let mut actors = Vec::new();
    push_actors(
        &mut actors,
        &state,
        None,
        1.0,
        Some(SECONDARY_ENTRY_DURATION.mul_add(0.5, SECONDARY_ENTRY_DELAY)),
        None,
        crate::views::SimplyLoveVisualPolicyView::default(),
    );
    let text_alpha = |expected: &str| {
        actors
            .iter()
            .find_map(|actor| match actor {
                Actor::Text { content, color, .. } if content.as_ref() == expected => {
                    Some(color[3])
                }
                _ => None,
            })
            .expect("expected title secondary text actor")
    };
    approx(text_alpha(info.as_ref()), 0.5);
    approx(text_alpha(groove.as_ref()), 0.5);
}

#[test]
fn title_rows_use_simply_love_stagger() {
    approx(row_exit_alpha(0, Some(0.0)), 1.0);
    approx(row_exit_alpha(0, Some(ROW_EXIT_DURATION * 0.5)), 0.5);
    approx(row_exit_alpha(0, Some(ROW_EXIT_DURATION)), 0.0);

    approx(row_exit_alpha(3, Some(ROW_STAGGER * 3.0)), 1.0);
    approx(
        row_exit_alpha(3, Some(ROW_EXIT_DURATION.mul_add(0.5, ROW_STAGGER * 3.0))),
        0.5,
    );
    approx(
        row_exit_alpha(3, Some(ROW_STAGGER.mul_add(3.0, ROW_EXIT_DURATION))),
        0.0,
    );
}

#[test]
fn title_rows_stagger_in_downward_like_simply_love() {
    approx(row_entry_alpha(0, Some(0.0)), 0.0);
    approx(row_entry_alpha(0, Some(ROW_ENTRY_DURATION * 0.5)), 0.5);
    approx(row_entry_alpha(0, Some(ROW_ENTRY_DURATION)), 1.0);

    approx(row_entry_alpha(3, Some(ROW_STAGGER * 3.0)), 0.0);
    approx(
        row_entry_alpha(3, Some(ROW_ENTRY_DURATION.mul_add(0.5, ROW_STAGGER * 3.0))),
        0.5,
    );
    approx(
        row_entry_alpha(3, Some(ROW_STAGGER.mul_add(3.0, ROW_ENTRY_DURATION))),
        1.0,
    );
    approx(row_entry_alpha(3, None), 1.0);
}

#[test]
fn title_menu_returns_to_init_after_thirty_idle_seconds() {
    let mut state = init();

    assert!(matches!(
        update_attract::<()>(&mut state, ATTRACT_TIMEOUT - 1.0),
        ThemeEffect::None
    ));
    assert!(matches!(
        update_attract::<()>(&mut state, 1.0),
        ThemeEffect::Navigate(Screen::Init)
    ));
    assert!(matches!(update_attract::<()>(&mut state, 1.0), ThemeEffect::None));
}

#[test]
fn title_menu_input_restarts_attract_timeout() {
    let mut state = init();
    assert!(matches!(
        update_attract::<()>(&mut state, ATTRACT_TIMEOUT - 1.0),
        ThemeEffect::None
    ));

    let _ = handle_input::<()>(&mut state, &input(VirtualAction::p1_right));

    assert!(matches!(update_attract::<()>(&mut state, 1.0), ThemeEffect::None));
    approx(state.idle_elapsed, 1.0);
}

#[test]
fn focus_color_waits_for_glow_in_before_changing() {
    let mut state = init();
    move_selection(&mut state, 1);

    update::<()>(&mut state, FOCUS_GLOW_IN * 0.5);
    approx(state.row_anims[0].focus, 0.75);
    approx(state.row_anims[1].focus, 0.0);
    approx(state.row_anims[1].glow_alpha, 0.125);

    update::<()>(&mut state, FOCUS_GLOW_IN * 0.5);
    approx(state.row_anims[0].focus, 0.0);
    approx(state.row_anims[1].focus, 0.0);
    approx(state.row_anims[1].glow_alpha, FOCUS_GLOW_ALPHA);

    update::<()>(&mut state, FOCUS_GLOW_OUT * 0.5);
    approx(state.row_anims[1].focus, 0.75);
    approx(state.row_anims[1].glow_alpha, 0.125);

    update::<()>(&mut state, FOCUS_GLOW_OUT * 0.5);
    approx(state.row_anims[1].focus, 1.0);
    approx(state.row_anims[1].glow_alpha, 0.0);
}

#[test]
fn title_menu_left_and_up_move_previous() {
    assert_eq!(menu_nav_delta(VirtualAction::p1_left), Some(-1));
    assert_eq!(menu_nav_delta(VirtualAction::p1_menu_left), Some(-1));
    assert_eq!(menu_nav_delta(VirtualAction::p1_up), Some(-1));
    assert_eq!(menu_nav_delta(VirtualAction::p1_menu_up), Some(-1));
    assert_eq!(menu_nav_delta(VirtualAction::p2_left), Some(-1));
    assert_eq!(menu_nav_delta(VirtualAction::p2_menu_left), Some(-1));
    assert_eq!(menu_nav_delta(VirtualAction::p2_up), Some(-1));
    assert_eq!(menu_nav_delta(VirtualAction::p2_menu_up), Some(-1));
}

#[test]
fn title_menu_right_and_down_move_next() {
    assert_eq!(menu_nav_delta(VirtualAction::p1_right), Some(1));
    assert_eq!(menu_nav_delta(VirtualAction::p1_menu_right), Some(1));
    assert_eq!(menu_nav_delta(VirtualAction::p1_down), Some(1));
    assert_eq!(menu_nav_delta(VirtualAction::p1_menu_down), Some(1));
    assert_eq!(menu_nav_delta(VirtualAction::p2_right), Some(1));
    assert_eq!(menu_nav_delta(VirtualAction::p2_menu_right), Some(1));
    assert_eq!(menu_nav_delta(VirtualAction::p2_down), Some(1));
    assert_eq!(menu_nav_delta(VirtualAction::p2_menu_down), Some(1));
}

#[test]
fn movement_emits_change_sfx() {
    let mut state = init();
    let effect = handle_input::<()>(&mut state, &input(VirtualAction::p1_right));

    assert_eq!(state.selected_index, 1);
    assert!(matches!(
        effect,
        ThemeEffect::UiCue(UiCue::Change)
    ));
}

#[test]
fn start_emits_audio_before_navigation() {
    let mut state = init();
    let effect = handle_input::<()>(&mut state, &input(VirtualAction::p2_start));
    let ThemeEffect::Batch(effects) = effect else {
        panic!("expected batched start effect");
    };

    assert!(state.started_by_p2);
    assert!(matches!(
        &effects[0],
        ThemeEffect::UiCue(UiCue::Confirm)
    ));
    assert!(matches!(
        effects[1],
        ThemeEffect::Navigate(Screen::SelectProfile)
    ));
}

#[test]
fn prepared_shutdown_capability_adds_shutdown_action() {
    let mut state = init();
    sync_runtime_view(
        &mut state,
        MainMenuRuntimeView {
            allow_shutdown_host: true,
            ..MainMenuRuntimeView::default()
        },
    );
    state.selected_index = OPTION_COUNT;

    let ThemeEffect::Batch(effects) = handle_input::<()>(&mut state, &input(VirtualAction::p1_start))
    else {
        panic!("expected batched shutdown effect");
    };
    assert!(matches!(effects[1], ThemeEffect::Shutdown));
}

#[test]
fn removing_shutdown_capability_clamps_selection() {
    let mut state = init();
    state.selected_index = OPTION_COUNT;
    sync_runtime_view(&mut state, MainMenuRuntimeView::default());
    assert_eq!(state.selected_index, OPTION_COUNT - 1);
}

#[test]
fn prepared_chrome_preserves_optional_shutdown_row() {
    fn has_text(actors: &[Actor], expected: &str) -> bool {
        actors.iter().any(|actor| {
            matches!(actor, Actor::Text { content, .. } if content.as_str() == expected)
        })
    }

    let mut state = init();
    let gameplay = tr("Menu", "Gameplay");
    let options = tr("Menu", "Options");
    let exit = tr("Menu", "Exit");
    let shutdown = tr("Menu", "Shutdown");
    let actors = get_actors(&state, None, 1.0);
    assert!(has_text(&actors, &gameplay));
    assert!(has_text(&actors, &options));
    assert!(has_text(&actors, &exit));
    assert!(!has_text(&actors, &shutdown));

    sync_runtime_view(
        &mut state,
        MainMenuRuntimeView {
            allow_shutdown_host: true,
            ..MainMenuRuntimeView::default()
        },
    );
    let actors = get_actors(&state, None, 1.0);
    assert!(has_text(&actors, &shutdown));
}

#[test]
fn disabled_groovestats_pane_is_hidden() {
    fn has_text(actors: &[Actor], expected: &str) -> bool {
        actors.iter().any(|actor| {
            matches!(actor, Actor::Text { content, .. } if content.as_ref() == expected)
        })
    }

    let mut state = init();
    let disabled = MainMenuGrooveStatus::Error {
        boogie: false,
        kind: MainMenuGrooveError::Disabled,
    };
    assert!(build_groovestats_text(disabled).is_none());
    sync_runtime_view(
        &mut state,
        MainMenuRuntimeView {
            groovestats: disabled,
            ..MainMenuRuntimeView::default()
        },
    );
    let actors = get_actors(&state, None, 1.0);
    assert!(groovestats_text(&state).is_none());
    assert!(!has_text(
        &actors,
        tr("Menu", "GrooveStatsDisabled").as_ref()
    ));
    assert!(!has_text(&actors, tr("Menu", "Disabled").as_ref()));
}

#[test]
fn disabled_arrowcloud_pane_is_hidden_but_live_statuses_remain() {
    fn has_text(actors: &[Actor], expected: &str) -> bool {
        actors.iter().any(|actor| {
            matches!(actor, Actor::Text { content, .. } if content.as_ref() == expected)
        })
    }

    let disabled = MainMenuArrowCloudStatus::Error(MainMenuArrowCloudError::Disabled);
    assert!(build_arrowcloud_text(disabled).is_none());

    let mut state = init();
    sync_runtime_view(
        &mut state,
        MainMenuRuntimeView {
            arrowcloud: disabled,
            ..MainMenuRuntimeView::default()
        },
    );
    let actors = get_actors(&state, None, 1.0);
    assert!(arrowcloud_text(&state).is_none());
    assert!(!has_text(
        &actors,
        tr("Menu", "ArrowCloudDisabled").as_ref()
    ));

    sync_runtime_view(
        &mut state,
        MainMenuRuntimeView {
            arrowcloud: MainMenuArrowCloudStatus::Connected,
            ..MainMenuRuntimeView::default()
        },
    );
    let actors = get_actors(&state, None, 1.0);
    assert!(has_text(
        &actors,
        tr("Menu", "ArrowCloudConnected").as_ref()
    ));

    let blocked = build_arrowcloud_text(MainMenuArrowCloudStatus::Error(
        MainMenuArrowCloudError::HostBlocked,
    ))
    .expect("ArrowCloud connection errors remain visible");
    assert_eq!(blocked.main, tr("Menu", "ArrowCloudDisabled"));
    assert_eq!(blocked.lines[0], Some(tr("Menu", "HostBlocked")));
}

#[test]
fn local_ip_feature_renders_before_groovestats_when_enabled() {
    fn text_index(actors: &[Actor], expected: &str) -> Option<usize> {
        actors.iter().position(|actor| {
            matches!(actor, Actor::Text { content, .. } if content.as_ref() == expected)
        })
    }

    let mut state = init();
    sync_runtime_view(
        &mut state,
        MainMenuRuntimeView {
            local_ip: Some(Arc::from("192.168.1.42")),
            ..MainMenuRuntimeView::default()
        },
    );
    let actors = get_actors(&state, None, 1.0);
    let ip_text = tr_fmt("Menu", "LocalIpAddress", &[("address", "192.168.1.42")]);
    let groove = build_groovestats_text(MainMenuGrooveStatus::default())
        .expect("default GrooveStats pane")
        .main;

    let ip_index = text_index(&actors, ip_text.as_ref()).expect("local IP text");
    let groove_index = text_index(&actors, groove.as_ref()).expect("GrooveStats text");
    assert!(ip_index < groove_index);
}

#[test]
fn title_menu_back_replays_intro_without_changing_exit_item() {
    let mut state = init();
    assert!(matches!(
        handle_raw_key_event::<()>(
            &mut state,
            &RawKeyboardEvent {
                code: KeyCode::Escape,
                pressed: true,
                repeat: false,
                timestamp: Instant::now(),
                host_nanos: 0,
            }
        ),
        ThemeEffect::Navigate(Screen::Init)
    ));
    assert!(matches!(
        handle_input::<()>(&mut state, &input(VirtualAction::p1_back)),
        ThemeEffect::Navigate(Screen::Init)
    ));

    state.runtime_view.dedicated_three_key_nav = true;
    let _ = handle_input::<()>(&mut state, &input(VirtualAction::p1_menu_left));
    let ThemeEffect::Batch(effects) =
        handle_input::<()>(&mut state, &input(VirtualAction::p1_menu_right))
    else {
        panic!("expected three-key cancel batch");
    };
    assert!(matches!(effects[1], ThemeEffect::Navigate(Screen::Init)));

    state.selected_index = 3;
    let ThemeEffect::Batch(effects) = handle_input::<()>(&mut state, &input(VirtualAction::p1_start))
    else {
        panic!("expected batched exit effect");
    };
    assert!(matches!(effects[1], ThemeEffect::Exit));
}

// Find Content sits between Options and Exit. The row indices are
// positional and Shutdown is reached by OPTION_COUNT rather than by name,
// so an off-by-one here silently turns "quit" into "browse" or moves the
// shutdown row onto something else.
#[test]
fn title_menu_rows_are_gameplay_options_find_content_exit() {
    let mut state = init();

    state.selected_index = 2;
    let ThemeEffect::Batch(effects) = handle_input::<()>(&mut state, &input(VirtualAction::p1_start))
    else {
        panic!("expected batched find-content effect");
    };
    assert!(matches!(
        effects[1],
        ThemeEffect::Navigate(Screen::ContentBrowser)
    ));

    let mut state = init();
    state.selected_index = 3;
    let ThemeEffect::Batch(effects) = handle_input::<()>(&mut state, &input(VirtualAction::p1_start))
    else {
        panic!("expected batched exit effect");
    };
    assert!(matches!(effects[1], ThemeEffect::Exit));

    // and Shutdown is still the row after Exit, not on top of it
    assert_eq!(OPTION_COUNT, 4);
}

// Adding Find Content made a fourth row, which put Exit at y=453 -- inside
// the footer bar that starts at 448 -- and Shutdown at 481, off a 480-tall
// screen. The pitch has to close up as rows are added, and must not change
// at all while there is still room.
#[test]
fn menu_rows_stay_above_the_footer_at_every_row_count() {
    deadlib_present::space::set_current_metrics(deadlib_present::space::Metrics::centered(
        854.0, 480.0,
    ));
    let logo = LogoParams::default();
    let logo_bottom = logo.top_margin + logo.target_h;
    let footer_top = 480.0 - MENU_FOOTER_RESERVE;

    // three rows: the spacing this theme was designed with, untouched
    approx(menu_row_layout(3, logo_bottom).1, MENU_ROW_SPACING);

    // four and five: tightened only as far as needed, and every row lands
    // above the footer
    for rows in 1..=(MAX_OPTION_COUNT + 1) {
        let (base_y, spacing) = menu_row_layout(rows, logo_bottom);
        assert!(base_y >= logo_bottom + MENU_EDGE_MARGIN);
        if rows <= OPTION_COUNT {
            approx(base_y, logo_bottom + MENU_BELOW_LOGO);
        }
        if rows <= MAX_OPTION_COUNT {
            assert!(spacing >= 20.0, "{rows} rows: pitch {spacing} is too small");
        }
        assert!(
            spacing <= MENU_ROW_SPACING,
            "{rows} rows: spacing {spacing} exceeds the design pitch"
        );
        let last = (rows as f32 - 1.0).mul_add(spacing, base_y);
        assert!(
            last <= footer_top,
            "{rows} rows: last row at {last} is below the footer top {footer_top}"
        );
    }
}

#[test]
fn cancel_transition_matches_simply_love_white_fade() {
    let (actors, duration) = cancel_transition();
    assert_eq!(duration, 1.0);
    assert_eq!(actors.len(), 1);
    let Actor::Sprite { tint, .. } = &actors[0] else {
        panic!("expected white cancel quad");
    };
    assert_eq!(*tint, [1.0, 1.0, 1.0, 0.0]);
}

#[test]
fn reset_for_entry_preserves_color_and_resets_selection() {
    let mut state = init();
    state.selected_index = 2;
    state.active_color_index = 7;
    state.rainbow_mode = true;
    state.idle_elapsed = ATTRACT_TIMEOUT - 1.0;

    reset_for_entry(&mut state);

    assert_eq!(state.selected_index, 0);
    assert_eq!(state.active_color_index, 7);
    assert!(!state.rainbow_mode);
    approx(state.idle_elapsed, 0.0);
}
