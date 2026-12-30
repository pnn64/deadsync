use super::*;

impl App {
    pub(super) fn apply_select_music_join(&mut self, join_side: profile_data::PlayerSide) {
        let session = profile::get_session_snapshot();
        let play_style = session.play_style;
        let p1_pref =
            profile::preferred_difficulty_for_side(profile_data::PlayerSide::P1, play_style);
        let p2_pref =
            profile::preferred_difficulty_for_side(profile_data::PlayerSide::P2, play_style);

        let active_profiles = profile_data::runtime_active_profiles();
        let session_view = music_session_view(
            session,
            active_profiles
                .each_ref()
                .map(profile_data::active_profile_is_guest),
        );
        let sm = &mut self.state.screens.select_music_state;
        sm.apply_player_join(session_view, join_side, [p1_pref, p2_pref]);
        self.state.session.preferred_difficulty_index = sm.step_slots()[0].1;
    }

    pub(super) fn try_handle_late_join(&mut self, ev: &InputEvent) -> bool {
        let screen = self.state.screens.current_screen;
        let screen_allows_join = match screen {
            CurrentScreen::SelectMusic => self.state.screens.select_music_state.allows_late_join(),
            CurrentScreen::SelectCourse => {
                self.state.screens.select_course_state.allows_late_join()
            }
            CurrentScreen::SelectColor
            | CurrentScreen::SelectStyle
            | CurrentScreen::SelectPlayMode => true,
            _ => false,
        };
        if !screen_allows_join || !ev.pressed {
            return false;
        }
        let join_side = match ev.action {
            VirtualAction::p1_start => profile_data::PlayerSide::P1,
            VirtualAction::p2_start => profile_data::PlayerSide::P2,
            _ => return false,
        };
        let session = profile::get_session_snapshot();
        let Some(joined_style) =
            profile_data::late_join_play_style(session.play_style, session.joined_mask, join_side)
        else {
            return false;
        };

        let coin = config::runtime::get().coin;
        if !self.state.coin.join_player(coin) {
            self.state
                .shell
                .interaction
                .show_message("INSERT COIN".to_string(), Instant::now());
            return true;
        }

        debug_assert!(self.theme_effect_scratch.is_empty());

        profile::set_session_joined(true, true);
        profile::set_session_play_style(joined_style);
        let show_select_profile = config::runtime::get().machine_show_select_profile;
        let join_profile = if show_select_profile {
            profile_data::ActiveProfile::Guest
        } else {
            profile_data::app_runtime::default_profile_for_side(
                &crate::local_profiles::configured_default_profiles(),
                join_side,
            )
        };
        let joined_profile = profile::set_active_profile_for_side(join_side, join_profile);
        self.state.session.combo_carry[profile_data::player_side_index(join_side)] =
            joined_profile.current_combo;
        if let Some(backend) = self.backend.as_mut() {
            self.dynamic_media.set_profile_avatar_for_side(
                &mut self.asset_manager,
                backend,
                join_side,
                joined_profile.avatar_path,
            );
        }

        if screen == CurrentScreen::SelectStyle {
            self.state
                .screens
                .select_style_state
                .sync_runtime(crate::select_flow::runtime_view());
            self.state
                .screens
                .select_style_state
                .set_selected_index(if joined_style.is_pump() { 4 } else { 1 });
        } else if screen == CurrentScreen::SelectColor {
            self.state
                .screens
                .select_color_mut()
                .sync_runtime(crate::select_flow::runtime_view());
        } else if screen == CurrentScreen::SelectPlayMode {
            self.state
                .screens
                .select_play_mode_state
                .sync_runtime(crate::select_flow::runtime_view());
        }
        if screen == CurrentScreen::SelectMusic {
            self.apply_select_music_join(join_side);
            // Per Simply-Love-SM5#741: when the Select Profile screen is on,
            // prompt the late-joining player with the profile-select widget
            // instead of silently leaving them as Guest.
            if show_select_profile {
                self.state
                    .screens
                    .select_music_state
                    .open_late_join_profile_overlay(join_side, &mut self.theme_effect_scratch);
            }
        }

        self.theme_effect_scratch
            .push(ThemeEffect::Runtime(RuntimeRequest::Audio(
                AudioRequest::PlayUiCue(UiCue::Confirm),
            )));
        true
    }

    pub(super) fn route_operator_menu_button(&mut self, ev: &InputEvent) -> bool {
        match operator_menu_button_route(self.state.screens.current_screen, ev.pressed, ev.action) {
            OperatorMenuButtonRoute::Ignore => return false,
            OperatorMenuButtonRoute::ConsumeLocked => return true,
            OperatorMenuButtonRoute::NavigateOptions => {}
        }

        info!("{SERVICE_SWITCH_PRESSED}");
        self.state
            .shell
            .interaction
            .show_message(SERVICE_SWITCH_PRESSED.to_string(), Instant::now());
        self.state.session = reset_operator_profile_session();
        self.state.screens.course_evaluation = Default::default();
        self.state.gameplay_offset_save_prompt = None;
        self.handle_navigation_action_after_prompt(CurrentScreen::Options);
        true
    }


    /* -------------------- keyboard: map -> route -------------------- */

    #[inline(always)]
    pub(super) fn handle_theme_input_result(
        &mut self,
        event_loop: &ActiveEventLoop,
        result: ThemeInputResult,
        label: &str,
    ) -> bool {
        let has_effect = !matches!(result.effect, ThemeEffect::None);
        if has_effect && let Err(e) = self.handle_action(result.effect, event_loop) {
            deadlib_log::error!("Failed to handle {label} raw key action: {e}");
        }
        result.consumed || has_effect
    }

    /// Typed text, the key that typed it where the platform says, and whether
    /// it is the key repeating: the Content Browser types only with keys that
    /// are not a player's buttons.
    #[inline(always)]
    pub(super) fn handle_key_text(
        &mut self,
        event_loop: &ActiveEventLoop,
        text: &str,
        typed_by: Option<deadlib_platform::input::KeyCode>,
        repeat: bool,
    ) {
        let action = match raw_key_text_route(self.state.screens.current_screen) {
            RawKeyTextRoute::ManageLocalProfiles => self
                .state
                .screens
                .manage_local_profiles_state
                .handle_text(text),
            RawKeyTextRoute::ContentBrowser => {
                debug_assert!(self.theme_effect_scratch.is_empty());
                self.state.screens.content_browser_state.handle_text(
                    text,
                    typed_by,
                    repeat,
                    &mut self.theme_effect_scratch,
                );
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Content Browser text input action: {e}");
                }
                return;
            }
            RawKeyTextRoute::Options => {
                let ctrl_held = self.state.shell.interaction.controls().ctrl();
                debug_assert!(self.theme_effect_scratch.is_empty());
                self.state.screens.options_state.handle_raw_key(
                    None,
                    Some(text),
                    ctrl_held,
                    &mut self.theme_effect_scratch,
                );
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Options text input action: {e}");
                }
                return;
            }
            RawKeyTextRoute::SelectMusic => {
                let controls = self.state.shell.interaction.controls();
                let (ctrl, shift, alt, logo) = (
                    controls.ctrl(),
                    controls.shift(),
                    controls.alt(),
                    controls.logo(),
                );
                debug_assert!(self.theme_effect_scratch.is_empty());
                self.state.screens.select_music_state.handle_raw_key(
                    None,
                    Some(text),
                    ctrl,
                    shift,
                    alt,
                    logo,
                    &mut self.theme_effect_scratch,
                );
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Select Music text input action: {e}");
                }
                return;
            }
            RawKeyTextRoute::PlayerOptions => {
                let ctrl_held = self.state.shell.interaction.controls().ctrl();
                let Some(po_state) = self.state.screens.player_options_state.as_mut() else {
                    return;
                };
                debug_assert!(self.theme_effect_scratch.is_empty());
                po_state.handle_raw_key(
                    None,
                    Some(text),
                    ctrl_held,
                    &mut self.theme_effect_scratch,
                );
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Player Options text input action: {e}");
                }
                return;
            }
            RawKeyTextRoute::Ignore => ThemeEffect::None,
        };
        if matches!(action, ThemeEffect::None) {
            return;
        }
        if let Err(e) = self.handle_action(action, event_loop) {
            deadlib_log::error!("Failed to handle text input action: {e}");
        }
    }

    #[inline(always)]
    pub(super) fn handle_raw_key_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        raw_key: RawKeyboardEvent,
    ) -> bool {
        use deadlib_platform::input::KeyCode;

        self.state
            .shell
            .interaction
            .controls_mut()
            .update_modifier(raw_key.code, raw_key.pressed);

        let ctrl_held = self.state.shell.interaction.controls().ctrl();
        let shift_held = self.state.shell.interaction.controls().shift();
        let alt_held = self.state.shell.interaction.controls().alt();
        let logo_held = self.state.shell.interaction.controls().logo();

        if raw_key_alt_f4_quit(raw_key.pressed, raw_key.code, alt_held) {
            info!("Alt+F4 quit shortcut pressed. Shutting down.");
            event_loop.exit();
            return true;
        }

        match raw_key_screen_route(self.state.screens.current_screen) {
            RawKeyScreenRoute::Sandbox => {
                let action = self.state.screens.sandbox_state.handle_raw_key(&raw_key);
                if !matches!(action, ThemeEffect::None) {
                    if let Err(e) = self.handle_action(action, event_loop) {
                        deadlib_log::error!("Failed to handle Sandbox raw key action: {e}");
                    }
                    return true;
                }
            }
            RawKeyScreenRoute::Menu => {
                self.sync_main_menu_runtime_view();
                let action = self.state.screens.menu_state.handle_raw_key(&raw_key);
                if self.handle_theme_input_result(event_loop, action, "Menu") {
                    return true;
                }
            }
            RawKeyScreenRoute::Mappings => {
                let action = self.state.screens.mappings_state.handle_raw_key(&raw_key);
                if !matches!(action, ThemeEffect::None)
                    && let Err(e) = self.handle_action(action, event_loop)
                {
                    deadlib_log::error!("Failed to handle Mappings raw key action: {e}");
                }
                // On the Mappings screen, arrows/Enter/Escape are handled entirely
                // via raw keycodes; do not route through the virtual keymap.
                return true;
            }
            RawKeyScreenRoute::ManageLocalProfiles => {
                let result = self
                    .state
                    .screens
                    .manage_local_profiles_state
                    .handle_raw_key(&raw_key);
                if self.handle_theme_input_result(event_loop, result, "ManageLocalProfiles") {
                    return true;
                }
            }
            RawKeyScreenRoute::OverscanAdjustment => {
                // The overscan screen owns the W/A/S/D/I/J/K/L adjustment keys so they
                // do not also fire as virtual P1 pad directions. Other keys (arrows,
                // Enter, Escape) fall through to the virtual keymap for menu/pad nav.
                if self
                    .state
                    .screens
                    .overscan_adjustment_state
                    .handle_raw_key(&raw_key)
                {
                    return true;
                }
            }
            RawKeyScreenRoute::Input => {
                let action = self.state.screens.input_state.handle_raw_key(&raw_key);
                if !matches!(action, ThemeEffect::None) {
                    if let Err(e) = self.handle_action(action, event_loop) {
                        deadlib_log::error!("Failed to handle Input raw key action: {e}");
                    }
                    return true;
                }
            }
            RawKeyScreenRoute::ContentBrowser => {
                debug_assert!(self.theme_effect_scratch.is_empty());
                let consumed = self
                    .state
                    .screens
                    .content_browser_state
                    .handle_raw_key(&raw_key, &mut self.theme_effect_scratch);
                let has_effect = !self.theme_effect_scratch.is_empty();
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Content Browser raw key action: {e}");
                }
                if consumed || has_effect {
                    return true;
                }
            }
            RawKeyScreenRoute::ConfigurePads => {
                // `0` tares the focused threshold(s) to the live reading.
                if self
                    .state
                    .screens
                    .pad_config_state
                    .handle_raw_key(&raw_key, shift_held)
                {
                    return true;
                }
            }
            RawKeyScreenRoute::Options => {
                debug_assert!(self.theme_effect_scratch.is_empty());
                let consumed = self.state.screens.options_state.handle_raw_key(
                    Some(&raw_key),
                    None,
                    ctrl_held,
                    &mut self.theme_effect_scratch,
                );
                let has_effect = !self.theme_effect_scratch.is_empty();
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Options raw key action: {e}");
                }
                if consumed || has_effect {
                    return true;
                }
            }
            RawKeyScreenRoute::SelectMusic => {
                // Route screen-specific raw key handling (e.g., F7 fetch) to the screen
                debug_assert!(self.theme_effect_scratch.is_empty());
                let consumed = self.state.screens.select_music_state.handle_raw_key(
                    Some(&raw_key),
                    None,
                    ctrl_held,
                    shift_held,
                    alt_held,
                    logo_held,
                    &mut self.theme_effect_scratch,
                );
                let has_effect = !self.theme_effect_scratch.is_empty();
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Select Music raw key action: {e}");
                }
                if consumed || has_effect {
                    return true;
                }
            }
            RawKeyScreenRoute::PlayerOptions => {
                // Let the setting-search overlay consume its keys first: Ctrl+F to
                // open, then Backspace/Enter/Escape/arrows/Tab while open.
                if let Some(po_state) = self.state.screens.player_options_state.as_mut() {
                    debug_assert!(self.theme_effect_scratch.is_empty());
                    let consumed = po_state.handle_raw_key(
                        Some(&raw_key),
                        None,
                        ctrl_held,
                        &mut self.theme_effect_scratch,
                    );
                    let has_effect = !self.theme_effect_scratch.is_empty();
                    if let Err(e) = self.drain_theme_effects(event_loop) {
                        deadlib_log::error!("Failed to handle Player Options search key: {e}");
                    }
                    if consumed || has_effect {
                        return true;
                    }
                }
                let returns_to_select_music = self
                    .state
                    .screens
                    .player_options_state
                    .as_ref()
                    .is_some_and(|state| {
                        state.selection().return_screen
                            == CurrentScreen::SelectMusic
                    });
                if returns_to_select_music {
                    debug_assert!(self.theme_effect_scratch.is_empty());
                    let consumed = self
                        .state
                        .screens
                        .select_music_state
                        .handle_player_options_mute_hotkey(
                            &raw_key,
                            &mut self.theme_effect_scratch,
                        );
                    let has_effect = !self.theme_effect_scratch.is_empty();
                    if let Err(e) = self.drain_theme_effects(event_loop) {
                        deadlib_log::error!("Failed to handle Player Options mute action: {e}");
                    }
                    if consumed || has_effect {
                        return true;
                    }
                }
            }
            RawKeyScreenRoute::Practice => {
                if practice_reload_shortcut(
                    raw_key.pressed,
                    raw_key.repeat,
                    raw_key.code,
                    ctrl_held,
                    shift_held,
                    self.input_route_policy(CurrentScreen::Practice)
                        .keyboard_features,
                ) {
                    self.try_practice_reload(event_loop, "Ctrl+Shift+R");
                    return true;
                }
                debug_assert!(self.theme_effect_scratch.is_empty());
                let consumed = if let Some(state) = self.state.screens.practice_state.as_mut() {
                    crate::gameplay_runtime::handle_practice_raw_key(
                        state,
                        &raw_key,
                        &mut self.audio,
                        &self.gameplay_sfx,
                        &mut self.music_clock,
                        &mut self.theme_effect_scratch,
                    )
                } else {
                    false
                };
                if let Err(e) = self.drain_theme_effects(event_loop) {
                    deadlib_log::error!("Failed to handle Practice raw key action: {e}");
                }
                if consumed {
                    return true;
                }
            }
            RawKeyScreenRoute::Evaluation => {
                if self.state.screens.evaluation_departure.is_some() {
                    return true;
                }
                self.state.screens.evaluation_state.handle_raw_key(&raw_key);
                let shortcut = evaluation_raw_key_shortcut(
                    raw_key.pressed,
                    raw_key.repeat,
                    raw_key.code,
                    ctrl_held,
                    shift_held,
                    self.input_route_policy(CurrentScreen::Evaluation)
                        .keyboard_features,
                    self.state.session.course_run.is_some(),
                    self.evaluation_submission_retry_available(),
                    !self.state.screens.course_evaluation.pages.is_empty(),
                );
                match shortcut {
                    Some(EvaluationRawKeyShortcut::GameplayRestart) => {
                        self.try_gameplay_restart(event_loop, "Ctrl+R");
                        return true;
                    }
                    Some(EvaluationRawKeyShortcut::GameplayReload) => {
                        self.try_gameplay_reload(event_loop, "Ctrl+Shift+R");
                        return true;
                    }
                    Some(EvaluationRawKeyShortcut::PracticeFromEvaluation) => {
                        if self.try_practice_from_eval(event_loop, "Ctrl+P") {
                            return true;
                        }
                    }
                    Some(EvaluationRawKeyShortcut::RetrySubmissions) => {
                        self.retry_evaluation_submissions();
                        return true;
                    }
                    Some(EvaluationRawKeyShortcut::StepCourseEvalPage(delta)) => {
                        self.step_course_eval_page(delta);
                        return true;
                    }
                    None => {}
                }
            }
            RawKeyScreenRoute::None => {}
        }
        let queued_input_plan = queued_input_flush_plan(
            self.state.screens.current_screen,
            &self.state.shell.transition,
        );

        let app_raw_shortcut = app_raw_key_shortcut(
            raw_key.pressed,
            raw_key.repeat,
            raw_key.code,
            ctrl_held,
            shift_held,
            alt_held,
            self.state.shell.frame_stats.enabled(),
        );
        if raw_key.pressed && raw_key.code == KeyCode::F3 {
            if matches!(
                app_raw_shortcut,
                Some(AppRawKeyShortcut::FrameStatsCycleAnchor)
            ) {
                // Ctrl+Shift+F3: move the frame-stats overlay to the next corner (runtime only).
                if !raw_key.repeat && self.state.shell.frame_stats.enabled() {
                    let num_players = self
                        .state
                        .screens
                        .gameplay_state
                        .as_ref()
                        .map(|state| state.num_players())
                        .unwrap_or(1);
                    let two_player = frame_stats_two_player(
                        deadsync_profile::compat::get_session_play_style(),
                        num_players,
                    );
                    let anchor = self.state.shell.frame_stats.cycle_anchor(two_player);
                    config::runtime_update::update_frame_stats_overlay_anchor(anchor.to_key());
                    debug!("Frame stats overlay corner {anchor:?}");
                }
            } else if matches!(
                app_raw_shortcut,
                Some(AppRawKeyShortcut::FrameStatsToggleStyle)
            ) {
                // Ctrl+Alt+F3: switch the overlay presentation (detailed ↔ minimal).
                if !raw_key.repeat && self.state.shell.frame_stats.enabled() {
                    let style = self.state.shell.frame_stats.toggle_style();
                    config::runtime_update::update_frame_stats_overlay_style(style.label());
                    debug!("Frame stats overlay style {}", style.label());
                }
            } else if matches!(app_raw_shortcut, Some(AppRawKeyShortcut::FrameStatsToggle)) {
                if !raw_key.repeat {
                    let on = self.state.shell.frame_stats.toggle();
                    // Only auto-place when the user hasn't positioned it themselves; otherwise
                    // restore the remembered corner (persisted across toggles and restarts).
                    if on {
                        self.state.shell.frame_stats.use_default_anchor();
                    }
                    debug!("Frame stats overlay {}", if on { "ON" } else { "OFF" });
                }
            } else if matches!(app_raw_shortcut, Some(AppRawKeyShortcut::CycleOverlayMode)) {
                let mode = self.state.shell.cycle_overlay_mode();
                debug!("Overlay {}", self.state.shell.overlay_mode.label());
                config::runtime_update::update_show_stats_mode(mode);
                self.state.screens.options_state.sync_show_stats_mode(mode);
            }
        }
        if matches!(
            app_raw_shortcut,
            Some(AppRawKeyShortcut::ToggleTranslatedTitles)
        ) {
            let new_value = !config::runtime::get().translated_titles;
            config::runtime_update::update_translated_titles(new_value);
            self.state
                .screens
                .options_state
                .sync_translated_titles(new_value);
            self.ui_sfx.play_cue(&mut self.audio, UiCue::Change);
        }
        // Screen-specific Escape handling resides in per-screen raw handlers now

        if queued_input_plan.is_none() {
            self.input.clear();
            self.lights.clear_button_pressed();
            self.clear_gameplay_input_events();
            return true;
        }
        false
    }

    #[inline(always)]
    pub(super) fn handle_live_key_event(&mut self, event_loop: &ActiveEventLoop, raw_key: RawKeyboardEvent) {
        let gameplay_screen = self.state.screens.current_screen == CurrentScreen::Gameplay;
        let handled_started = self
            .state
            .shell
            .gameplay_input_trace
            .handler_started(gameplay_screen);

        let key = self.input.key_event(raw_key);
        let controls = self.state.shell.interaction.controls_mut();
        if key.system_mask & VirtualAction::system_fast_forward.bit() != 0 {
            controls.set_fast_forward(raw_key.pressed);
        }
        if key.system_mask & VirtualAction::system_slow_down.bit() != 0 {
            controls.set_slow_down(raw_key.pressed);
        }
        let start_screen = self.state.screens.current_screen;
        if !self.handle_raw_key_event(event_loop, raw_key)
            && start_screen == self.state.screens.current_screen
        {
            if gameplay_screen {
                let start_screen = self.state.screens.current_screen;
                if let Some(gameplay_ev) = gameplay_raw_key_event(&raw_key)
                    && let Err(e) = self.route_gameplay_event(event_loop, gameplay_ev)
                {
                    deadlib_log::error!("Failed to handle gameplay raw key: {e}");
                    event_loop.exit();
                    return;
                }
                if !gameplay_dispatch_continues(
                    start_screen,
                    self.state.screens.current_screen,
                    &self.state.shell.transition,
                ) {
                    return;
                }
            }

            let Some(plan) = queued_input_flush_plan(start_screen, &self.state.shell.transition)
            else {
                return;
            };
            let mut batch = QueuedInputBatchState::new();
            let events = self.input.map_key(key, Instant::now);
            if let Err(e) = self.dispatch_input_batch(event_loop, plan, &mut batch, events) {
                deadlib_log::error!("Failed to handle input: {e}");
                event_loop.exit();
                return;
            }
        }

        if let Some(handled_started) = handled_started {
            self.state.shell.gameplay_input_trace.note_key_handler(
                gameplay_screen,
                raw_key.repeat,
                elapsed_us_since(handled_started),
            );
        }
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[inline(always)]
    pub(super) fn handle_unix_window_keyboard(
        &mut self,
        event_loop: &ActiveEventLoop,
        key_event: &deadlib_window::event::KeyEvent<'_>,
    ) {
        if !self.accepts_live_input() {
            return;
        }
        if let Some(raw_key) =
            crate::input::window_keyboard_event(key_event, Instant::now(), host_time::now_nanos())
            && self.keyboard_handover.window_key(&raw_key)
        {
            self.handle_live_key_event(event_loop, raw_key);
        }
    }

    /* -------------------- pad event routing -------------------- */

    #[inline(always)]
    pub(super) fn handle_pad_event(&mut self, event_loop: &ActiveEventLoop, ev: PadEvent) {
        // Press-feedback gif: on any SMX panel press/release outside gameplay, play
        // the pack's `press` animation on that panel's low-priority layer. Gated on
        // smx_panel_lights; gated on non-gameplay so the judgement/sustain layers
        // (which are higher priority) own gameplay fully.
        let current_screen = self.state.screens.current_screen;
        if current_screen != CurrentScreen::Gameplay {
            let input_policy = self.input_route_policy(current_screen);
            if let Some(plan) = smx_panel_press_feedback_plan(
                input_policy.smx_input,
                input_policy.smx_panel_lights,
                current_screen,
                &self.smx_blackout_synced,
                &ev,
            ) {
                self.smx_panels
                    .on_raw_panel(plan.pad_slot, plan.panel, plan.pressed);
            }
        }

        let Some(plan) = queued_input_flush_plan(current_screen, &self.state.shell.transition)
        else {
            self.input.clear();
            self.lights.clear_button_pressed();
            self.clear_gameplay_input_events();
            return;
        };
        let mut batch = QueuedInputBatchState::new();
        let events = self.input.map_pad(&ev, Instant::now);
        if let Err(e) = self.dispatch_input_batch(event_loop, plan, &mut batch, events) {
            error!("Failed to handle pad input: {e}");
            event_loop.exit();
        }
    }

    // legacy virtual-action dispatcher removed; screens own their input

    #[cfg(any())]
    #[inline(always)]
    pub(super) fn poll_gamepad_and_dispatch(&mut self, _event_loop: &ActiveEventLoop) {}

}
