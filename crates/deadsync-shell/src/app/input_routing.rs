use super::App;
use crate::ActiveTheme;
use crate::input::{
    GameplayQueuedEvent, GameplayRawKeyEvent, GameplayRawKeyRouteContext, PreScreenInputContext,
    PreScreenInputRoute, QueuedInputBatchState, QueuedInputEventRoute, QueuedInputFlushPlan,
    allowed_gameplay_raw_action, gameplay_raw_key_route_plan, pre_screen_input_route,
    queued_input_flush_plan, raw_keyboard_capture_enabled,
};
use deadsync_config as config;
use deadsync_gameplay::RawKeyAction;
use deadsync_input::{self as logical_input, InputEvent};
use deadsync_theme::evaluation::ThemeEvaluation;
use deadsync_theme::profile_picker::ThemeProfilePicker;
use deadsync_theme::app_requests::AppEffect as ThemeEffect;
use deadsync_theme_simply_love::screens;
use deadsync_theme::Screen as CurrentScreen;
use std::error::Error;
use deadlib_window::event_loop::ActiveEventLoop;

impl App {
    pub(super) fn flush_due_input_events(
        &mut self,
        event_loop: &ActiveEventLoop,
        between_snapshots: bool,
    ) -> Result<bool, Box<dyn Error>> {
        // Capture before inspecting the queue, including when debounce is idle.
        // Queued raw edges keep both clocks at the previous settled boundary.
        let candidate = crate::input_delivery::InputBoundary::capture();
        self.settled_input.advance_if_drained(&self.pending_inputs, candidate);
        let Some(plan) = queued_input_flush_plan(
            self.state.screens.current_screen,
            &self.state.shell.transition,
        ) else {
            self.input.clear();
            self.lights.clear_button_pressed();
            return Ok(false);
        };
        if !self.input.has_pending() {
            return Ok(false);
        }
        let mut batch = QueuedInputBatchState::new();
        let settled_at = self.settled_input.instant;
        let emitted_at = std::time::Instant::now();
        if between_snapshots {
            while let Some(events) = self.input.next_due_between_snapshots(settled_at, emitted_at) {
                self.dispatch_input_batch(event_loop, plan, &mut batch, events)?;
            }
        } else {
            while let Some(events) = self.input.next_due(settled_at, emitted_at) {
                self.dispatch_input_batch(event_loop, plan, &mut batch, events)?;
            }
        }
        Ok(batch.flushed)
    }

    pub(super) fn dispatch_input_batch(
        &mut self,
        event_loop: &ActiveEventLoop,
        plan: QueuedInputFlushPlan,
        batch: &mut QueuedInputBatchState,
        events: impl IntoIterator<Item = InputEvent>,
    ) -> Result<(), Box<dyn Error>> {
        for ev in events {
            batch.note_event();
            match plan.route_mapped_event(batch) {
                QueuedInputEventRoute::Skip => break,
                QueuedInputEventRoute::Gameplay => {
                    self.route_gameplay_event(event_loop, GameplayQueuedEvent::Input(ev))?;
                }
                QueuedInputEventRoute::Screen => self.route_input_event(event_loop, ev)?,
            }
            // One physical press must not act on two screens, including when
            // its first action starts a fade before the current screen changes.
            plan.note_dispatched_event(
                batch,
                self.state.screens.current_screen,
                &self.state.shell.transition,
            );
        }
        Ok(())
    }

    #[inline(always)]
    pub(super) fn route_gameplay_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        ev: GameplayQueuedEvent,
    ) -> Result<(), Box<dyn Error>> {
        self.state
            .shell
            .gameplay_input_trace
            .note_queued_input_if_enabled();
        match ev {
            GameplayQueuedEvent::Input(ev) => self.route_input_event(event_loop, ev),
            GameplayQueuedEvent::RawKey(ev) => {
                self.route_gameplay_raw_key_event(event_loop, ev);
                Ok(())
            }
        }
    }

    fn route_gameplay_raw_key_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        ev: GameplayRawKeyEvent,
    ) {
        let plan = gameplay_raw_key_route_plan(
            ev,
            GameplayRawKeyRouteContext {
                screen: self.state.screens.current_screen,
                gameplay_state_active: self.state.screens.gameplay_state.is_some(),
                offset_prompt_active: self.state.gameplay_offset_save_prompt.is_some(),
                shift_held: self.state.shell.interaction.controls().shift(),
                ctrl_held: self.state.shell.interaction.controls().ctrl(),
            },
        );
        let Some(plan) = plan else {
            return;
        };
        let audio_snapshot = crate::gameplay_runtime::snapshot(&mut self.music_clock);
        let Some(gs) = self.state.screens.gameplay_state.as_mut() else {
            return;
        };
        gs.set_raw_modifier_state(plan.shift_held, plan.ctrl_held);
        let now_music_time = gs.music_time_from_audio_snapshot(audio_snapshot);
        let action = gs.handle_queued_raw_key_input(
            plan.input,
            plan.modifier_key,
            plan.pressed,
            plan.timestamp,
            now_music_time,
            plan.allow_commands,
        );
        crate::gameplay_runtime::drain(
            gs,
            &mut self.audio,
            &self.gameplay_sfx,
            &mut self.music_clock,
        );
        match allowed_gameplay_raw_action(
            action,
            self.state.play_input_policy.keyboard_features,
            self.state.session.course_run.is_some(),
        ) {
            Some(RawKeyAction::Restart) => {
                self.try_gameplay_restart(event_loop, "Ctrl+R");
            }
            Some(RawKeyAction::Reload) => {
                self.try_gameplay_reload(event_loop, "Ctrl+Shift+R");
            }
            _ => {}
        }
    }

    pub(super) fn route_input_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        ev: InputEvent,
    ) -> Result<(), Box<dyn Error>> {
        self.sync_light_input(&ev);
        if ev.pressed
            && matches!(
                ev.action,
                logical_input::VirtualAction::p1_coin | logical_input::VirtualAction::p2_coin
            )
        {
            let coin = config::runtime::get().coin;
            if matches!(coin.mode, config::coin::CoinMode::Pay) {
                self.state.coin.insert_coin();
                self.sync_main_menu_runtime_view();
                let credits = self.state.coin.credits(coin);
                let session = deadsync_profile::compat::get_session_snapshot();
                let joined_players = [
                    deadsync_profile::PlayerSide::P1,
                    deadsync_profile::PlayerSide::P2,
                ]
                .into_iter()
                .filter(|side| session.side_joined(*side))
                .count()
                .max(1) as u32;
                let message = if self.state.screens.current_screen == CurrentScreen::Evaluation
                    && self.state.coin.set_over(coin, std::time::Instant::now())
                    && credits >= joined_players
                {
                    "PRESS START TO CONTINUE".to_string()
                } else {
                    format!("CREDITS {credits}")
                };
                self.state
                    .shell
                    .interaction
                    .show_message(message, std::time::Instant::now());
            }
            return Ok(());
        }
        if self.route_operator_menu_button(&ev) {
            return Ok(());
        }
        if self.route_gameplay_offset_prompt_input(event_loop, &ev) {
            return Ok(());
        }
        let current_screen = self.state.screens.current_screen;
        if matches!(current_screen, CurrentScreen::Evaluation | CurrentScreen::SelectMusic)
            && let Some(arena) = self.arena.as_mut()
            && arena.overlay_visible(current_screen)
        {
            if ev.pressed && let Some(side) = arena.input(ev.action) {
                self.state.shell.screenshot.request(Some(side));
            }
            return Ok(());
        }
        if current_screen == CurrentScreen::Evaluation
            && ev.pressed
            && matches!(
                ev.action,
                logical_input::VirtualAction::p1_start
                    | logical_input::VirtualAction::p2_start
                    | logical_input::VirtualAction::p1_back
                    | logical_input::VirtualAction::p2_back
            )
        {
            let coin = config::runtime::get().coin;
            if self.state.coin.set_over(coin, std::time::Instant::now()) {
                let is_start = matches!(
                    ev.action,
                    logical_input::VirtualAction::p1_start | logical_input::VirtualAction::p2_start
                );
                if is_start
                    && matches!(coin.mode, config::coin::CoinMode::Pay)
                    && !self.state.coin.premium_free_active()
                {
                    let session = deadsync_profile::compat::get_session_snapshot();
                    let joined_players = [
                        deadsync_profile::PlayerSide::P1,
                        deadsync_profile::PlayerSide::P2,
                    ]
                    .into_iter()
                    .filter(|side| session.side_joined(*side))
                    .count()
                    .max(1) as u8;
                    if self.state.coin.continue_play(coin, joined_players) {
                        // The evaluation handler performs the normal transition back to the wheel.
                    } else {
                        self.state
                            .shell
                            .interaction
                            .show_message("INSERT COIN".to_string(), std::time::Instant::now());
                        return Ok(());
                    }
                } else {
                    return self
                        .handle_action(ThemeEffect::Navigate(CurrentScreen::Menu), event_loop);
                }
            }
        }
        if current_screen == CurrentScreen::Menu
            && ev.pressed
            && matches!(
                ev.action,
                logical_input::VirtualAction::p1_start | logical_input::VirtualAction::p2_start
            )
        {
            let coin = config::runtime::get().coin;
            if !matches!(coin.mode, config::coin::CoinMode::Home)
                && self.state.session.session_start_time.is_none()
            {
                if !self.state.coin.begin_play(coin) {
                    self.state
                        .shell
                        .interaction
                        .show_message("INSERT COIN".to_string(), std::time::Instant::now());
                    self.sync_main_menu_runtime_view();
                    return Ok(());
                }
                self.begin_play_session();
            }
        }
        let input_policy = self.input_route_policy(current_screen);
        let mut ev = ev;
        if !matches!(
            current_screen,
            CurrentScreen::Gameplay
                | CurrentScreen::Practice
                | CurrentScreen::Input
                | CurrentScreen::ConfigurePads
        ) {
            let mut menu_ev = ev;
            menu_ev.action = screens::input::menu_action(
                ev.action,
                config::runtime::get().game_flag,
                input_policy.only_dedicated_menu_buttons,
            );
            if self.try_handle_late_join(&menu_ev) {
                return self.drain_theme_effects(event_loop);
            }
            if current_screen != CurrentScreen::SelectMusic {
                ev = menu_ev;
            }
        }
        let evaluation_test_input_active = current_screen == CurrentScreen::Evaluation
            && ActiveTheme::evaluation_test_input_pane_active(
                &self.state.screens.evaluation_state,
            );
        match pre_screen_input_route(
            ev.pressed,
            ev.action,
            PreScreenInputContext {
                screen: current_screen,
                only_dedicated_menu_buttons: input_policy.only_dedicated_menu_buttons,
                evaluation_test_input_active,
                gameplay_offset_prompt_active: self.state.gameplay_offset_save_prompt.is_some(),
                course_active: self.state.session.course_run.is_some(),
            },
        ) {
            PreScreenInputRoute::Dispatch => {}
            PreScreenInputRoute::Consume => return Ok(()),
            PreScreenInputRoute::RequestScreenshot(side) => {
                self.state.shell.screenshot.request(side);
                return Ok(());
            }
            PreScreenInputRoute::Restart => {
                self.try_gameplay_restart(event_loop, "Restart button");
                return Ok(());
            }
        }
        if current_screen == CurrentScreen::Gameplay {
            debug_assert!(self.theme_effect_scratch.is_empty());
            if let Some(gs) = self.state.screens.gameplay_state.as_mut() {
                let action = crate::gameplay_runtime::handle_input(
                    gs,
                    &ev,
                    self.input.physical_input(&ev),
                    &mut self.audio,
                    &self.gameplay_sfx,
                    &mut self.music_clock,
                );
                self.handle_gameplay_action(action, event_loop);
            } else if self.pending_gameplay_init.is_some() {
                // Native InputFilter retains edges while ScreenGameplay loads.
                self.pending_gameplay_lua_inputs.push((ev, self.input.physical_input(&ev)));
            }
            return Ok(());
        }
        if current_screen == CurrentScreen::Practice {
            debug_assert!(self.theme_effect_scratch.is_empty());
            if let Some(state) = self.state.screens.practice_state.as_mut() {
                crate::gameplay_runtime::handle_practice_input(
                    state,
                    &ev,
                    &mut self.audio,
                    &self.gameplay_sfx,
                    &mut self.music_clock,
                    &mut self.theme_effect_scratch,
                );
            }
            return self.drain_theme_effects(event_loop);
        }
        if current_screen == CurrentScreen::SelectProfile {
            debug_assert!(self.theme_effect_scratch.is_empty());
            ActiveTheme::handle_profile_picker_input(
                &mut self.state.screens.select_profile_state,
                &ev,
                &mut self.theme_effect_scratch,
            );
            return self.drain_theme_effects(event_loop);
        }
        if current_screen == CurrentScreen::ArrowCloudLogin {
            debug_assert!(self.theme_effect_scratch.is_empty());
            screens::arrowcloud_login::handle_input(
                &mut self.state.screens.arrowcloud_login_state,
                &ev,
                &mut self.theme_effect_scratch,
            );
            return self.drain_theme_effects(event_loop);
        }
        if current_screen == CurrentScreen::GrooveStatsLogin {
            debug_assert!(self.theme_effect_scratch.is_empty());
            screens::groovestats_login::handle_input(
                &mut self.state.screens.groovestats_login_state,
                &ev,
                &mut self.theme_effect_scratch,
            );
            return self.drain_theme_effects(event_loop);
        }
        if current_screen == CurrentScreen::SelectMusic {
            debug_assert!(self.theme_effect_scratch.is_empty());
            screens::select_music::handle_input(
                &mut self.state.screens.select_music_state,
                &ev,
                self.state.shell.interaction.controls().shift(),
                &mut self.theme_effect_scratch,
            );
            return self.drain_theme_effects(event_loop);
        }
        if current_screen == CurrentScreen::SelectCourse {
            debug_assert!(self.theme_effect_scratch.is_empty());
            screens::select_course::handle_input(
                &mut self.state.screens.select_course_state,
                &ev,
                &mut self.theme_effect_scratch,
            );
            return self.drain_theme_effects(event_loop);
        }
        if current_screen == CurrentScreen::Options {
            debug_assert!(self.theme_effect_scratch.is_empty());
            let change = self.updater_view.refresh();
            screens::options::sync_updater_panels(
                &mut self.state.screens.options_state,
                self.updater_view.view(),
                change.update,
                change.ffmpeg,
                change.workshop,
            );
            screens::options::handle_input(
                &mut self.state.screens.options_state,
                &self.asset_manager,
                self.updater_view.view(),
                &ev,
                &mut self.theme_effect_scratch,
            );
            return self.drain_theme_effects(event_loop);
        }
        if current_screen == CurrentScreen::PlayerOptions {
            debug_assert!(self.theme_effect_scratch.is_empty());
            if let Some(state) = self.state.screens.player_options_state.as_mut() {
                state.handle_input(
                    &self.asset_manager,
                    &ev,
                    &mut self.theme_effect_scratch,
                );
            }
            return self.drain_theme_effects(event_loop);
        }
        if current_screen == CurrentScreen::OverscanAdjustment {
            debug_assert!(self.theme_effect_scratch.is_empty());
            screens::overscan_adjustment::handle_input(
                &mut self.state.screens.overscan_adjustment_state,
                &ev,
                &mut self.theme_effect_scratch,
            );
            return self.drain_theme_effects(event_loop);
        }
        if current_screen == CurrentScreen::SmxAssignPads {
            debug_assert!(self.theme_effect_scratch.is_empty());
            screens::smx_assign::handle_input(
                &mut self.state.screens.smx_assign_state,
                &ev,
                &mut self.theme_effect_scratch,
            );
            return self.drain_theme_effects(event_loop);
        }
        let action = match self.state.screens.current_screen {
            CurrentScreen::Menu => {
                self.sync_main_menu_runtime_view();
                self.state.session.remember_menu_start(&ev);
                self.state.screens.menu_state.handle_input(&ev)
            }
            CurrentScreen::SelectProfile => unreachable!("Select Profile uses the flat buffer"),
            CurrentScreen::SelectColor => {
                screens::select_color::handle_input(self.state.screens.select_color_mut(), &ev)
            }
            CurrentScreen::ArrowCloudLogin | CurrentScreen::GrooveStatsLogin => {
                unreachable!("QR login input uses the flat buffer")
            }
            CurrentScreen::SelectStyle => {
                screens::select_style::handle_input(&mut self.state.screens.select_style_state, &ev)
            }
            CurrentScreen::SelectPlayMode => screens::select_mode::handle_input(
                &mut self.state.screens.select_play_mode_state,
                &ev,
            ),
            CurrentScreen::ProfileLoad => {
                screens::profile_load::handle_input(&mut self.state.screens.profile_load_state, &ev)
            }
            CurrentScreen::Options => unreachable!("Options input routed directly"),
            CurrentScreen::ContentBrowser => screens::content_browser::handle_input(
                &mut self.state.screens.content_browser_state,
                &ev,
            ),
            CurrentScreen::Credits => {
                screens::credits::handle_input(&mut self.state.screens.credits_state, &ev)
            }
            CurrentScreen::ManageLocalProfiles => screens::manage_local_profiles::handle_input(
                &mut self.state.screens.manage_local_profiles_state,
                &ev,
            ),
            CurrentScreen::Mappings => {
                screens::mappings::handle_input(&mut self.state.screens.mappings_state, &ev)
            }
            CurrentScreen::Input => {
                screens::input::handle_input(&mut self.state.screens.input_state, &ev)
            }
            CurrentScreen::ConfigurePads => screens::pad_config::handle_input(
                &mut self.state.screens.pad_config_state,
                &ev,
                self.state.shell.interaction.controls().shift(),
            ),
            CurrentScreen::TestLights => {
                screens::test_lights::handle_input(&mut self.state.screens.test_lights_state, &ev)
            }
            CurrentScreen::OverscanAdjustment => {
                unreachable!("Overscan Adjustment input uses the flat buffer")
            }
            CurrentScreen::SmxAssignPads => unreachable!("SMX Assign input uses the flat buffer"),
            CurrentScreen::SelectMusic => unreachable!("Select Music input routed directly"),
            CurrentScreen::SelectCourse => {
                unreachable!("Select Course input uses the flat buffer")
            }
            CurrentScreen::PlayerOptions => unreachable!("Player Options input routed directly"),
            CurrentScreen::Evaluation => ActiveTheme::handle_evaluation_input(
                &mut self.state.screens.evaluation_state,
                &ev,
            ),
            screen @ (CurrentScreen::EvaluationSummary
            | CurrentScreen::Initials
            | CurrentScreen::GameOver)
                if self.state.screens.session_end.is_some() =>
            {
                self.state.screens.session_end.as_mut().unwrap().input(screen, &ev)
            }
            CurrentScreen::EvaluationSummary => {
                let num_stages = self.post_select_display_stage_count(
                    config::runtime::get().show_course_individual_scores,
                );
                screens::evaluation_summary::handle_input(
                    &mut self.state.screens.evaluation_summary_state,
                    num_stages,
                    &ev,
                )
            }
            CurrentScreen::Initials => {
                screens::initials::handle_input(&mut self.state.screens.initials_state, &ev)
            }
            CurrentScreen::GameOver => {
                screens::gameover::handle_input(&mut self.state.screens.gameover_state, &ev)
            }
            CurrentScreen::Sandbox => {
                screens::sandbox::handle_input(&mut self.state.screens.sandbox_state, &ev)
            }
            CurrentScreen::Init => {
                use logical_input::VirtualAction;
                let startup = &mut self.state.screens.startup_load;
                if !ev.pressed
                    || !matches!(
                        ev.action,
                        VirtualAction::p1_start | VirtualAction::p2_start
                            | VirtualAction::p1_back | VirtualAction::p2_back
                    )
                {
                    ThemeEffect::None
                } else if startup.is_loading() {
                    startup.request_replaygain_skip(&self.content_reload);
                    ThemeEffect::None
                } else {
                    ThemeEffect::Navigate(CurrentScreen::Menu)
                }
            }
            CurrentScreen::Gameplay => unreachable!("Gameplay input routed directly"),
            CurrentScreen::Practice => unreachable!("Practice input uses the flat buffer"),
        };
        if matches!(action, ThemeEffect::None) {
            return Ok(());
        }
        self.handle_action(action, event_loop)
    }

    #[inline(always)]
    pub(super) fn sync_gameplay_input_capture(&self) {
        let capture_enabled = raw_keyboard_capture_enabled(
            self.accepts_live_input(),
            self.state.screens.current_screen,
            &self.state.shell.transition,
            cfg!(windows),
        );
        deadlib_input_native::set_raw_keyboard_capture_enabled(capture_enabled);
    }

    #[inline(always)]
    pub(super) fn clear_gameplay_input_events(&mut self) {
        self.pending_gameplay_lua_inputs.clear();
        if let Some(state) = self.state.screens.gameplay_state.as_mut() { state.clear_song_lua_inputs(); }
        deadlib_input_native::set_raw_keyboard_capture_enabled(false);
    }
}
