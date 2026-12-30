use super::super::*;
use deadlib_assets::AssetView;
use deadsync_profile as profile_data;

// Small helpers to let the app dispatcher manage hold-to-scroll without exposing fields
pub const fn on_nav_press(state: &mut State, dir: NavDirection) {
    state.nav_key_held_direction = Some(dir);
    let repeat_delay = nav_repeat_delay(state.view);
    screen_input::reset_hold_repeat(
        &mut state.nav_key_held_for,
        &mut state.nav_key_next_repeat_at,
        repeat_delay,
    );
}

pub fn on_nav_release(state: &mut State, dir: NavDirection) {
    if state.nav_key_held_direction == Some(dir) {
        state.nav_key_held_direction = None;
        let repeat_delay = nav_repeat_delay(state.view);
        screen_input::reset_hold_repeat(
            &mut state.nav_key_held_for,
            &mut state.nav_key_next_repeat_at,
            repeat_delay,
        );
    }
}

pub(in crate::screens::options) const fn on_lr_press(state: &mut State, delta: isize) {
    state.nav_lr_held_direction = Some(delta);
    screen_input::reset_hold_repeat(
        &mut state.nav_lr_held_for,
        &mut state.nav_lr_next_repeat_at,
        NAV_INITIAL_HOLD_DELAY,
    );
}

pub(in crate::screens::options) fn on_lr_release(state: &mut State, delta: isize) {
    if state.nav_lr_held_direction == Some(delta) {
        state.nav_lr_held_direction = None;
        screen_input::reset_hold_repeat(
            &mut state.nav_lr_held_for,
            &mut state.nav_lr_next_repeat_at,
            NAV_INITIAL_HOLD_DELAY,
        );
    }
}

pub(in crate::screens::options) fn apply_submenu_choice_delta(
    state: &mut State,
    asset_manager: &dyn AssetView,
    delta: isize,
    wrap: NavWrap,
) -> Option<ThemeEffect> {
    if !matches!(state.submenu_transition, SubmenuTransition::None) {
        return None;
    }
    let kind = match state.view {
        OptionsView::Submenu(k) => k,
        _ => return None,
    };
    let rows = submenu_rows(kind);
    if rows.is_empty() {
        return None;
    }
    let Some(row_index) = submenu_visible_row_to_actual(state, kind, state.sub_selected) else {
        // Exit row – no choices to change.
        return None;
    };

    if let Some(row) = rows.get(row_index) {
        // Block cycling disabled rows (e.g. dedicated menu buttons when unmapped).
        if is_submenu_row_disabled(state, kind, row.id) {
            return None;
        }
        if matches!(kind, SubmenuKind::Sound) {
            match row.id {
                SubRowId::MasterVolume => {
                    if adjust_ms_value(
                        &mut state.master_volume_pct,
                        delta,
                        VOLUME_MIN_PERCENT,
                        VOLUME_MAX_PERCENT,
                    ) {
                        clear_render_cache(state);
                        let percent = state.master_volume_pct as u8;
                        queue_volume_change(state, AudioVolumeTarget::Master, percent);
                        return Some(ThemeEffect::None);
                    }
                    return None;
                }
                SubRowId::SfxVolume => {
                    if adjust_ms_value(
                        &mut state.sfx_volume_pct,
                        delta,
                        VOLUME_MIN_PERCENT,
                        VOLUME_MAX_PERCENT,
                    ) {
                        clear_render_cache(state);
                        let percent = state.sfx_volume_pct as u8;
                        queue_volume_change(state, AudioVolumeTarget::Sfx, percent);
                        return Some(ThemeEffect::None);
                    }
                    return None;
                }
                SubRowId::AssistTickVolume => {
                    if adjust_ms_value(
                        &mut state.assist_tick_volume_pct,
                        delta,
                        VOLUME_MIN_PERCENT,
                        VOLUME_MAX_PERCENT,
                    ) {
                        clear_render_cache(state);
                        let percent = state.assist_tick_volume_pct as u8;
                        queue_volume_change(state, AudioVolumeTarget::AssistTick, percent);
                        return Some(ThemeEffect::None);
                    }
                    return None;
                }
                SubRowId::MusicVolume => {
                    if adjust_ms_value(
                        &mut state.music_volume_pct,
                        delta,
                        VOLUME_MIN_PERCENT,
                        VOLUME_MAX_PERCENT,
                    ) {
                        clear_render_cache(state);
                        let percent = state.music_volume_pct as u8;
                        queue_volume_change(state, AudioVolumeTarget::Music, percent);
                        return Some(ThemeEffect::None);
                    }
                    return None;
                }
                _ => {}
            }
        }
        if matches!(kind, SubmenuKind::Sound) && row.id == SubRowId::GlobalOffset {
            if adjust_ms_value(
                &mut state.global_offset_ms,
                delta,
                GLOBAL_OFFSET_MIN_MS,
                GLOBAL_OFFSET_MAX_MS,
            ) {
                queue_sfx(state, "assets/sounds/change_value.ogg");
                clear_render_cache(state);
                let milliseconds = state.global_offset_ms;
                queue_audio(state, AudioRequest::SetGlobalOffsetMillis(milliseconds));
                return Some(ThemeEffect::None);
            }
            return None;
        }
        if matches!(kind, SubmenuKind::SmxConfig) && row.id == SubRowId::SmxDefaultLightBrightness {
            // Numeric placeholder row: adjust the percent directly (like the volume
            // rows) instead of cycling a choice list.
            if adjust_ms_value(
                &mut state.smx_default_light_brightness_pct,
                delta,
                VOLUME_MIN_PERCENT,
                VOLUME_MAX_PERCENT,
            ) {
                queue_sfx(state, "assets/sounds/change_value.ogg");
                clear_render_cache(state);
                return Some(options_config_effect(
                    crate::SimplyLoveOptionsConfigRequest::SmxDefaultLightBrightness(
                        state.smx_default_light_brightness_pct as u8,
                    ),
                ));
            }
            return None;
        }
        if matches!(kind, SubmenuKind::Graphics) && row.id == SubRowId::MaxFpsValue {
            if adjust_max_fps_value_choice(state, delta, wrap) {
                queue_sfx(state, "assets/sounds/change_value.ogg");
                clear_render_cache(state);
            }
            return None;
        }
        if matches!(kind, SubmenuKind::Graphics) && row.id == SubRowId::VisualDelay {
            if adjust_ms_value(
                &mut state.visual_delay_ms,
                delta,
                VISUAL_DELAY_MIN_MS,
                VISUAL_DELAY_MAX_MS,
            ) {
                queue_sfx(state, "assets/sounds/change_value.ogg");
                clear_render_cache(state);
                return Some(options_config_effect(
                    crate::SimplyLoveOptionsConfigRequest::VisualDelayMillis(state.visual_delay_ms),
                ));
            }
            return None;
        }
        if matches!(kind, SubmenuKind::InputBackend) && row.id == SubRowId::Debounce {
            if adjust_ms_value(
                &mut state.input_debounce_ms,
                delta,
                INPUT_DEBOUNCE_MIN_MS,
                INPUT_DEBOUNCE_MAX_MS,
            ) {
                queue_sfx(state, "assets/sounds/change_value.ogg");
                clear_render_cache(state);
                return Some(options_config_effect(
                    crate::SimplyLoveOptionsConfigRequest::InputDebounceMillis(
                        state.input_debounce_ms,
                    ),
                ));
            }
            return None;
        }
        if matches!(kind, SubmenuKind::NullOrDieOptions) {
            match row.id {
                SubRowId::Fingerprint => {
                    if adjust_tenths_value(
                        &mut state.null_or_die_fingerprint_tenths,
                        delta,
                        NULL_OR_DIE_POSITIVE_MS_MIN_TENTHS,
                        NULL_OR_DIE_POSITIVE_MS_MAX_TENTHS,
                    ) {
                        queue_sfx(state, "assets/sounds/change_value.ogg");
                        clear_render_cache(state);
                        return Some(null_or_die_config_effect(
                            crate::SimplyLoveNullOrDieConfigRequest::FingerprintTenths(
                                state.null_or_die_fingerprint_tenths,
                            ),
                        ));
                    }
                    return None;
                }
                SubRowId::Window => {
                    if adjust_tenths_value(
                        &mut state.null_or_die_window_tenths,
                        delta,
                        NULL_OR_DIE_POSITIVE_MS_MIN_TENTHS,
                        NULL_OR_DIE_POSITIVE_MS_MAX_TENTHS,
                    ) {
                        queue_sfx(state, "assets/sounds/change_value.ogg");
                        clear_render_cache(state);
                        return Some(null_or_die_config_effect(
                            crate::SimplyLoveNullOrDieConfigRequest::WindowTenths(
                                state.null_or_die_window_tenths,
                            ),
                        ));
                    }
                    return None;
                }
                SubRowId::Step => {
                    if adjust_tenths_value(
                        &mut state.null_or_die_step_tenths,
                        delta,
                        NULL_OR_DIE_POSITIVE_MS_MIN_TENTHS,
                        NULL_OR_DIE_POSITIVE_MS_MAX_TENTHS,
                    ) {
                        queue_sfx(state, "assets/sounds/change_value.ogg");
                        clear_render_cache(state);
                        return Some(null_or_die_config_effect(
                            crate::SimplyLoveNullOrDieConfigRequest::StepTenths(
                                state.null_or_die_step_tenths,
                            ),
                        ));
                    }
                    return None;
                }
                SubRowId::MagicOffset => {
                    if adjust_tenths_value(
                        &mut state.null_or_die_magic_offset_tenths,
                        delta,
                        NULL_OR_DIE_MAGIC_OFFSET_MIN_TENTHS,
                        NULL_OR_DIE_MAGIC_OFFSET_MAX_TENTHS,
                    ) {
                        queue_sfx(state, "assets/sounds/change_value.ogg");
                        clear_render_cache(state);
                        return Some(null_or_die_config_effect(
                            crate::SimplyLoveNullOrDieConfigRequest::MagicOffsetTenths(
                                state.null_or_die_magic_offset_tenths,
                            ),
                        ));
                    }
                    return None;
                }
                _ => {}
            }
        }
    }

    let choices = row_choices(state, kind, rows, row_index);
    let num_choices = choices.len();
    if num_choices == 0 {
        return None;
    }
    let mut action: Option<ThemeEffect> = None;
    if row_index >= submenu_choice_indices(state, kind).len()
        || row_index >= submenu_cursor_indices(state, kind).len()
    {
        return None;
    }
    let choice_index =
        submenu_cursor_indices(state, kind)[row_index].min(num_choices.saturating_sub(1));
    let cur = choice_index as isize;
    let n = num_choices as isize;
    let raw = cur + delta;
    let mut new_index = match wrap {
        NavWrap::Wrap => raw.rem_euclid(n) as usize,
        NavWrap::Clamp => raw.clamp(0, n - 1) as usize,
    };
    if new_index >= num_choices {
        new_index = num_choices.saturating_sub(1);
    }
    if new_index == choice_index {
        return None;
    }
    let selected_choice = choices
        .get(new_index)
        .map(|choice| choice.as_ref().to_string());
    drop(choices);

    submenu_choice_indices_mut(state, kind)[row_index] = new_index;
    submenu_cursor_indices_mut(state, kind)[row_index] = new_index;
    let inline_x = borrow_submenu_row_layout(state, asset_manager, kind, row_index)
        .filter(|layout| layout.inline_row)
        .and_then(|layout| layout.centers.get(new_index).copied());
    if let Some(x) = inline_x {
        state.sub_inline_x = x;
    }
    let preview = requestline_sound_preview(state, kind, rows[row_index].id, new_index);
    queue_sfx(state, preview.unwrap_or("assets/sounds/change_value.ogg"));

    if matches!(kind, SubmenuKind::Coin) {
        let request = match rows[row_index].id {
            SubRowId::CoinMode => crate::SimplyLoveCoinConfigRequest::Mode(
                COIN_MODE_VALUES.get(new_index).copied().unwrap_or_default(),
            ),
            SubRowId::EventMode => {
                crate::SimplyLoveCoinConfigRequest::EventMode(yes_no_from_choice(new_index))
            }
            SubRowId::CoinsPerCredit => {
                crate::SimplyLoveCoinConfigRequest::CoinsPerCredit(new_index as u8 + 1)
            }
            SubRowId::SongsPerPlay => {
                crate::SimplyLoveCoinConfigRequest::SongsPerPlay(new_index as u8 + 1)
            }
            SubRowId::PremiumFree => crate::SimplyLoveCoinConfigRequest::PremiumFreeMinutes(
                PREMIUM_MINUTE_VALUES.get(new_index).copied().unwrap_or(0),
            ),
            SubRowId::PremiumGrace => crate::SimplyLoveCoinConfigRequest::PremiumFreeGraceSeconds(
                PREMIUM_GRACE_VALUES.get(new_index).copied().unwrap_or(0),
            ),
            SubRowId::ContinueOnGiveUp => {
                crate::SimplyLoveCoinConfigRequest::ContinueOnGiveUp(yes_no_from_choice(new_index))
            }
            SubRowId::LongSongTime => crate::SimplyLoveCoinConfigRequest::LongSongSeconds(
                LONG_SONG_VALUES.get(new_index).copied().unwrap_or(150),
            ),
            SubRowId::MarathonSongTime => crate::SimplyLoveCoinConfigRequest::MarathonSongSeconds(
                MARATHON_SONG_VALUES.get(new_index).copied().unwrap_or(300),
            ),
            _ => return None,
        };
        clear_submenu_visible_rows_cache(state);
        action = Some(coin_config_effect(request));
    } else if matches!(kind, SubmenuKind::System) {
        let row = &rows[row_index];
        match row.id {
            SubRowId::Game => {
                action = Some(options_config_effect(
                    crate::SimplyLoveOptionsConfigRequest::Game(match new_index {
                        1 => deadsync_config::theme::GameFlag::Pump,
                        _ => deadsync_config::theme::GameFlag::Dance,
                    }),
                ));
            }
            SubRowId::Theme => {
                action = Some(options_config_effect(
                    crate::SimplyLoveOptionsConfigRequest::Theme(
                        deadsync_config::theme::ThemeFlag::from_choice(new_index),
                    ),
                ));
            }
            SubRowId::Language => {
                action = Some(options_config_effect(
                    crate::SimplyLoveOptionsConfigRequest::Language(language_flag_from_choice(
                        new_index,
                    )),
                ));
            }
            SubRowId::LogLevel => {
                action = Some(options_config_effect(
                    crate::SimplyLoveOptionsConfigRequest::LogLevel(log_level_from_choice(
                        new_index,
                    )),
                ));
            }
            SubRowId::LogFile => {
                action = Some(options_config_effect(
                    crate::SimplyLoveOptionsConfigRequest::LogToFile(new_index == 1),
                ));
            }
            SubRowId::DefaultScrollSpeed => {
                if let Some(setting) = state.system_scroll_speed_values.get(new_index).copied() {
                    action = Some(ThemeEffect::Runtime(
                        crate::SimplyLoveRuntimeRequest::Profile(
                            crate::SimplyLoveProfileRequest::SetMachineDefaultScrollSpeed(setting),
                        ),
                    ));
                }
            }
            SubRowId::DefaultScrollDirection => {
                if let Some(setting) = state.system_scroll_direction_values.get(new_index).copied()
                {
                    action = Some(ThemeEffect::Runtime(
                        crate::SimplyLoveRuntimeRequest::Profile(
                            crate::SimplyLoveProfileRequest::SetMachineDefaultScroll(setting),
                        ),
                    ));
                }
            }
            SubRowId::DefaultBackgroundFilter => {
                if let Some(setting) = state
                    .system_background_filter_values
                    .get(new_index)
                    .copied()
                {
                    action = Some(ThemeEffect::Runtime(
                        crate::SimplyLoveRuntimeRequest::Profile(
                            crate::SimplyLoveProfileRequest::SetMachineDefaultBackgroundFilter(
                                setting,
                            ),
                        ),
                    ));
                }
            }
            SubRowId::DefaultNoteSkin => {
                if let Some(skin_name) = selected_choice {
                    action = Some(ThemeEffect::Runtime(
                        crate::SimplyLoveRuntimeRequest::Profile(
                            crate::SimplyLoveProfileRequest::SetMachineDefaultNoteskin(
                                profile_data::NoteSkin::new(&skin_name),
                            ),
                        ),
                    ));
                }
            }
            _ => {}
        }
    } else if kind.is_graphics() {
        let row = &rows[row_index];
        if row.id == SubRowId::DisplayAspectRatio {
            let (cur_w, cur_h) = selected_resolution(state);
            rebuild_resolution_choices(state, cur_w, cur_h);
        }
        if row.id == SubRowId::DisplayResolution {
            rebuild_refresh_rate_choices(state);
        }
        if row.id == SubRowId::DisplayMode {
            let (cur_w, cur_h) = selected_resolution(state);
            rebuild_resolution_choices(state, cur_w, cur_h);
        }
        if row.id == SubRowId::RefreshRate && state.max_fps_at_load == 0 && !max_fps_enabled(state)
        {
            seed_max_fps_value_choice(state, 0);
        }
        if row.id == SubRowId::MaxFps && yes_no_from_choice(new_index) && state.max_fps_at_load == 0
        {
            seed_max_fps_value_choice(state, 0);
        }
        if row.id == SubRowId::FastNoteRendering {
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::FastNoteRendering(yes_no_from_choice(
                    new_index,
                )),
            ));
        }
        if row.id == SubRowId::ShowStats {
            let mode = new_index.min(3) as u8;
            action = Some(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Config(
                    crate::SimplyLoveConfigRequest::ShowOverlay(mode),
                ),
            ));
        }
        if row.id == SubRowId::ValidationLayers {
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::GfxDebug(yes_no_from_choice(new_index)),
            ));
        }
        if row.id == SubRowId::HideMouseCursor {
            action = Some(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Config(
                    crate::SimplyLoveConfigRequest::MouseCursorHidden(yes_no_from_choice(
                        new_index,
                    )),
                ),
            ));
        }
    } else if matches!(kind, SubmenuKind::InputBackend) {
        let row = &rows[row_index];
        if row.id == SubRowId::GamepadBackend {
            #[cfg(target_os = "windows")]
            {
                action = Some(options_config_effect(
                    crate::SimplyLoveOptionsConfigRequest::WindowsPadBackend(
                        windows_backend_from_choice(new_index),
                    ),
                ));
            }
        }
        #[cfg(target_os = "linux")]
        if row.id == SubRowId::AxisFix {
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::AxisFix(new_index == 1),
            ));
        }
        if row.id == SubRowId::UseFsrs {
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::UseFsrs(yes_no_from_choice(new_index)),
            ));
        }
        if row.id == SubRowId::MenuNavigation {
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::ThreeKeyNavigation(new_index == 1),
            ));
        }
        if row.id == SubRowId::OptionsNavigation {
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::ArcadeOptionsNavigation(new_index == 1),
            ));
        }
        if row.id == SubRowId::MenuButtons {
            state.pending_dedicated_menu_buttons = Some(new_index == 1);
        }
    } else if matches!(kind, SubmenuKind::SmxConfig) {
        let row = &rows[row_index];
        if row.id == SubRowId::SmxInput {
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::SmxInput(yes_no_from_choice(new_index)),
            ));
        }
        if row.id == SubRowId::SmxPanelLights {
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::SmxPanelLights(yes_no_from_choice(
                    new_index,
                )),
            ));
        }
        if row.id == SubRowId::SmxUnderglowTheme {
            action = Some(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Hardware(
                    crate::SimplyLoveHardwareRequest::SetSmxUnderglowTheme(yes_no_from_choice(
                        new_index,
                    )),
                ),
            ));
        }
        if row.id == SubRowId::SmxUnderglowGrb {
            action = Some(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Hardware(
                    crate::SimplyLoveHardwareRequest::SetSmxUnderglowGrb(new_index == 1),
                ),
            ));
        }
        if row.id == SubRowId::SmxManagesPadConfig {
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::SmxManagesPadConfig(yes_no_from_choice(
                    new_index,
                )),
            ));
        }
        if row.id == SubRowId::SmxDefaultPadConfig {
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::SmxDefaultPadConfig(
                    deadsync_input::devices::SmxPadPreset::from_index(new_index),
                ),
            ));
        }
        if row.id == SubRowId::SmxBgPack {
            let pack = if new_index == 0 {
                config::options::SmxPackName::default()
            } else {
                state
                    .smx_bg_pack_choices
                    .get(new_index - 1)
                    .map(|s| config::options::SmxPackName::parse(s))
                    .unwrap_or_default()
            };
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::SmxPadGifsPack(pack),
            ));
        }
        if row.id == SubRowId::SmxJudgePack {
            let pack = if new_index == 0 {
                config::options::SmxPackName::default()
            } else {
                state
                    .smx_judge_pack_choices
                    .get(new_index - 1)
                    .map(|s| config::options::SmxPackName::parse(s))
                    .unwrap_or_default()
            };
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::SmxJudgeGifsPack(pack),
            ));
        }
        if row.id == SubRowId::SmxIdleLights {
            // Index 0 = Firmware (release idle pads to the pad's built-in
            // lighting), 1 = Black (keep the LEDs and hold idle pads dark).
            action = Some(options_config_effect(
                crate::SimplyLoveOptionsConfigRequest::SmxIdleLightsBlack(new_index == 1),
            ));
        }
        if row.id == SubRowId::SmxSinglePadPlayer {
            // Pin the lone connected pad's serial to the chosen side (index 0 = P1,
            // 1 = P2). The SDK then relocates it to that slot. Row is only shown
            // with exactly one pad connected, so just take whichever slot has one.
            if let Some(request) = single_pad_assignment_request(&state.smx_assignment, new_index) {
                action = Some(ThemeEffect::Runtime(
                    crate::SimplyLoveRuntimeRequest::Hardware(request),
                ));
            }
        }
    } else if matches!(kind, SubmenuKind::Lights) {
        let row = &rows[row_index];
        let request = match row.id {
            SubRowId::LightsDriver => {
                crate::SimplyLoveLightsConfigRequest::Driver(lights_driver_from_index(new_index))
            }
            SubRowId::GameplayPadLights => crate::SimplyLoveLightsConfigRequest::GameplayPadLights(
                gameplay_pad_lights_from_index(new_index),
            ),
            SubRowId::LightsSimplifyBass => {
                crate::SimplyLoveLightsConfigRequest::SimplifyBass(yes_no_from_choice(new_index))
            }
            _ => return None,
        };
        action = Some(lights_config_effect(request));
    } else if matches!(kind, SubmenuKind::Machine) {
        let row = &rows[row_index];
        let enabled = new_index == 1;
        match row.id {
            SubRowId::PreferredColor => {
                state.active_color_index = new_index as i32;
                action = Some(ThemeEffect::Runtime(
                    crate::SimplyLoveRuntimeRequest::Config(
                        crate::SimplyLoveConfigRequest::PersistColor(state.active_color_index),
                    ),
                ));
            }
            id => {
                let request = match id {
                    SubRowId::SelectProfile => {
                        crate::SimplyLoveMachineConfigRequest::ShowSelectProfile(enabled)
                    }
                    SubRowId::SelectColor => {
                        crate::SimplyLoveMachineConfigRequest::ShowSelectColor(enabled)
                    }
                    SubRowId::SelectStyle => {
                        crate::SimplyLoveMachineConfigRequest::ShowSelectStyle(enabled)
                    }
                    SubRowId::PreferredStyle => {
                        crate::SimplyLoveMachineConfigRequest::PreferredPlayStyle(
                            machine_preferred_play_style_from_choice(new_index),
                        )
                    }
                    SubRowId::SelectPlayMode => {
                        crate::SimplyLoveMachineConfigRequest::ShowSelectPlayMode(enabled)
                    }
                    SubRowId::PreferredMode => {
                        crate::SimplyLoveMachineConfigRequest::PreferredPlayMode(
                            machine_preferred_play_mode_from_choice(new_index),
                        )
                    }
                    SubRowId::Font => crate::SimplyLoveMachineConfigRequest::Font(
                        machine_font_from_choice(new_index),
                    ),
                    SubRowId::BarColor => crate::SimplyLoveMachineConfigRequest::BarColor(
                        machine_bar_color_from_choice(new_index),
                    ),
                    SubRowId::EvaluationStyle => {
                        crate::SimplyLoveMachineConfigRequest::EvaluationStyle(
                            machine_evaluation_style_from_choice(new_index),
                        )
                    }
                    SubRowId::EvalSummary => {
                        crate::SimplyLoveMachineConfigRequest::ShowEvaluationSummary(enabled)
                    }
                    SubRowId::EasterEggs => {
                        crate::SimplyLoveMachineConfigRequest::EasterEggs(enabled)
                    }
                    SubRowId::ChristmasMode => {
                        crate::SimplyLoveMachineConfigRequest::ChristmasMode(enabled)
                    }
                    SubRowId::NiceSound => {
                        crate::SimplyLoveMachineConfigRequest::NiceSound(enabled)
                    }
                    SubRowId::NameEntry => {
                        crate::SimplyLoveMachineConfigRequest::ShowNameEntry(enabled)
                    }
                    SubRowId::GameoverScreen => {
                        crate::SimplyLoveMachineConfigRequest::ShowGameover(enabled)
                    }
                    SubRowId::MenuMusic => {
                        crate::SimplyLoveMachineConfigRequest::MenuMusic(enabled)
                    }
                    SubRowId::VisualStyle => crate::SimplyLoveMachineConfigRequest::VisualStyle(
                        visual_style_from_choice(new_index),
                    ),
                    SubRowId::ThemeVariant => crate::SimplyLoveMachineConfigRequest::SrpgVariant(
                        srpg_variant_from_choice(new_index),
                    ),
                    SubRowId::Replays => {
                        crate::SimplyLoveMachineConfigRequest::EnableReplays(enabled)
                    }
                    SubRowId::HeartRateMonitors => {
                        crate::SimplyLoveMachineConfigRequest::EnableHeartRateMonitors(enabled)
                    }
                    SubRowId::PerPlayerGlobalOffsets => {
                        crate::SimplyLoveMachineConfigRequest::AllowPerPlayerGlobalOffsets(enabled)
                    }
                    SubRowId::PackIniOffsets => {
                        crate::SimplyLoveMachineConfigRequest::PackIniOffsets(enabled)
                    }
                    SubRowId::DefaultSyncOffset => {
                        crate::SimplyLoveMachineConfigRequest::DefaultSyncOffset(
                            default_sync_offset_from_choice(new_index),
                        )
                    }
                    SubRowId::KeyboardFeatures => {
                        crate::SimplyLoveMachineConfigRequest::KeyboardFeatures(enabled)
                    }
                    SubRowId::VideoBgs => {
                        crate::SimplyLoveMachineConfigRequest::ShowVideoBackgrounds(enabled)
                    }
                    SubRowId::RandomBackgroundMode => {
                        crate::SimplyLoveMachineConfigRequest::RandomBackgroundMode(
                            random_background_mode_from_choice(new_index),
                        )
                    }
                    SubRowId::VersionOverlay => {
                        crate::SimplyLoveMachineConfigRequest::ShowVersionOverlay(enabled)
                    }
                    SubRowId::VersionOverlaySide => {
                        crate::SimplyLoveMachineConfigRequest::VersionOverlaySide(
                            version_overlay_side_from_choice(new_index),
                        )
                    }
                    SubRowId::ShowLocalIp => {
                        crate::SimplyLoveMachineConfigRequest::ShowLocalIp(enabled)
                    }
                    SubRowId::WriteCurrentScreen => {
                        crate::SimplyLoveMachineConfigRequest::WriteCurrentScreen(enabled)
                    }
                    _ => return None,
                };
                action = Some(machine_config_effect(request));
            }
        }
    } else if matches!(kind, SubmenuKind::Advanced) {
        let row = &rows[row_index];
        let request = match row.id {
            SubRowId::DefaultFailType => crate::SimplyLoveAdvancedConfigRequest::DefaultFailType(
                default_fail_type_from_choice(new_index),
            ),
            SubRowId::BannerCache => {
                crate::SimplyLoveAdvancedConfigRequest::BannerCache(new_index == 1)
            }
            SubRowId::CdTitleCache => {
                crate::SimplyLoveAdvancedConfigRequest::CdTitleCache(new_index == 1)
            }
            SubRowId::SongParsingThreads => {
                crate::SimplyLoveAdvancedConfigRequest::SongParsingThreads(
                    thread_count_from_choice(&state.software_thread_choices, new_index),
                )
            }
            SubRowId::CacheSongs => {
                crate::SimplyLoveAdvancedConfigRequest::CacheSongs(new_index == 1)
            }
            SubRowId::FastLoad => crate::SimplyLoveAdvancedConfigRequest::FastLoad(new_index == 1),
            SubRowId::AllowSongDeletion => {
                crate::SimplyLoveAdvancedConfigRequest::AllowSongDeletion(new_index == 1)
            }
            _ => return None,
        };
        action = Some(advanced_config_effect(request));
    } else if matches!(kind, SubmenuKind::NullOrDieOptions) {
        let row = &rows[row_index];
        let request = match row.id {
            SubRowId::SyncGraph => {
                crate::SimplyLoveNullOrDieConfigRequest::SyncGraph(match new_index {
                    0 => crate::SimplyLoveNullOrDieGraph::Frequency,
                    1 => crate::SimplyLoveNullOrDieGraph::BeatIndex,
                    _ => crate::SimplyLoveNullOrDieGraph::PostKernelFingerprint,
                })
            }
            SubRowId::GraphOrientation => {
                crate::SimplyLoveNullOrDieConfigRequest::GraphOrientation(if new_index == 1 {
                    crate::SimplyLoveGraphOrientation::Horizontal
                } else {
                    crate::SimplyLoveGraphOrientation::Vertical
                })
            }
            SubRowId::GraphOrigin => {
                crate::SimplyLoveNullOrDieConfigRequest::GraphOrigin(if new_index == 1 {
                    crate::SimplyLoveGraphOrigin::Top
                } else {
                    crate::SimplyLoveGraphOrigin::Bottom
                })
            }
            SubRowId::SyncConfidence => crate::SimplyLoveNullOrDieConfigRequest::ConfidencePercent(
                sync_confidence_from_choice(new_index),
            ),
            SubRowId::CacheResults => {
                crate::SimplyLoveNullOrDieConfigRequest::CacheResults(yes_no_from_choice(new_index))
            }
            SubRowId::PackSyncThreads => crate::SimplyLoveNullOrDieConfigRequest::PackSyncThreads(
                thread_count_from_choice(&state.software_thread_choices, new_index),
            ),
            SubRowId::KernelTarget => {
                crate::SimplyLoveNullOrDieConfigRequest::KernelTarget(if new_index == 1 {
                    crate::SimplyLoveSyncKernelTarget::Accumulator
                } else {
                    crate::SimplyLoveSyncKernelTarget::Digest
                })
            }
            SubRowId::KernelType => {
                crate::SimplyLoveNullOrDieConfigRequest::Kernel(if new_index == 1 {
                    crate::SimplyLoveSyncKernel::Loudest
                } else {
                    crate::SimplyLoveSyncKernel::Rising
                })
            }
            SubRowId::FullSpectrogram => crate::SimplyLoveNullOrDieConfigRequest::FullSpectrogram(
                yes_no_from_choice(new_index),
            ),
            _ => return None,
        };
        action = Some(null_or_die_config_effect(request));
    } else if matches!(kind, SubmenuKind::Course) {
        let row = &rows[row_index];
        let enabled = yes_no_from_choice(new_index);
        let request = match row.id {
            SubRowId::ShowRandomCourses => {
                crate::SimplyLoveCourseConfigRequest::ShowRandom(enabled)
            }
            SubRowId::ShowMostPlayed => {
                crate::SimplyLoveCourseConfigRequest::ShowMostPlayed(enabled)
            }
            SubRowId::ShowIndividualScores => {
                crate::SimplyLoveCourseConfigRequest::ShowIndividualScores(enabled)
            }
            SubRowId::AutosubmitIndividual => {
                crate::SimplyLoveCourseConfigRequest::AutosubmitIndividual(enabled)
            }
            SubRowId::AutosubmitPostFailPasses => {
                crate::SimplyLoveCourseConfigRequest::AutosubmitPostFailPasses(enabled)
            }
            _ => return None,
        };
        action = Some(course_config_effect(request));
    } else if matches!(kind, SubmenuKind::Gameplay) {
        let row = &rows[row_index];
        if row.id == SubRowId::DefaultJudgmentPalette {
            let id = state
                .judgment_palettes
                .palettes
                .get(new_index)
                .map(|entry| entry.id.clone())?;
            state.judgment_palettes.set_default_palette(&id).ok()?;
            action = Some(judgment_palettes_effect(state));
            clear_render_cache(state);
            return action;
        }
        let request = match row.id {
            SubRowId::BgBrightness => {
                crate::SimplyLoveGameplayConfigRequest::BackgroundBrightnessTenths(
                    new_index.min(10) as u8,
                )
            }
            SubRowId::CenteredP1Notefield => {
                crate::SimplyLoveGameplayConfigRequest::CenterPlayerOneNotefield(new_index == 1)
            }
            SubRowId::NoteScrollClock => crate::SimplyLoveGameplayConfigRequest::NoteScrollClock(
                config::audio::NoteScrollClock::from_choice(new_index),
            ),
            SubRowId::SongLuaMode => crate::SimplyLoveGameplayConfigRequest::SongLuaMode(
                config::options::SongLuaMode::from_choice(new_index),
            ),
            SubRowId::AnimatedBanners => {
                let mode = match new_index {
                    0 => config::theme::GameplayBannerMode::Static,
                    1 => config::theme::GameplayBannerMode::Once,
                    _ => config::theme::GameplayBannerMode::Loop,
                };
                crate::SimplyLoveGameplayConfigRequest::BannerMode(mode)
            }
            SubRowId::ZmodRatingBox => {
                crate::SimplyLoveGameplayConfigRequest::ZmodRatingBoxText(new_index == 1)
            }
            SubRowId::BpmDecimal => {
                crate::SimplyLoveGameplayConfigRequest::ShowBpmDecimal(new_index == 1)
            }
            SubRowId::BpmPosition => {
                crate::SimplyLoveGameplayConfigRequest::BpmNearField(new_index == 1)
            }
            SubRowId::DelayedBack => {
                crate::SimplyLoveGameplayConfigRequest::DelayedBack(new_index == 1)
            }
            _ => return None,
        };
        action = Some(gameplay_config_effect(request));
    } else if matches!(kind, SubmenuKind::Tournament) {
        let request = match rows[row_index].id {
            SubRowId::TournamentMode => {
                crate::SimplyLoveTournamentConfigRequest::Enabled(new_index == 1)
            }
            SubRowId::TournamentScoring => {
                crate::SimplyLoveTournamentConfigRequest::ScoringSystem(if new_index == 1 {
                    config::theme::TournamentScoringSystem::Itg
                } else {
                    config::theme::TournamentScoringSystem::Ex
                })
            }
            SubRowId::TournamentStepStats => {
                crate::SimplyLoveTournamentConfigRequest::StepStats(new_index == 1)
            }
            SubRowId::TournamentEnforceNoCmod => {
                crate::SimplyLoveTournamentConfigRequest::EnforceNoCmod(new_index == 1)
            }
            _ => return None,
        };
        action = Some(tournament_config_effect(request));
    } else if matches!(kind, SubmenuKind::Sound) {
        let row = &rows[row_index];
        match row.id {
            SubRowId::SoundDevice => {
                let device = sound_device_from_choice(state, new_index);
                state.audio_options.output_device = device;
                let current_rate = state.audio_options.sample_rate_hz;
                let rate_choice = sample_rate_choice_index(state, current_rate);
                queue_audio(state, AudioRequest::SetOutputDevice(device));
                if current_rate.is_some() && rate_choice == 0 {
                    state.audio_options.sample_rate_hz = None;
                    queue_audio(state, AudioRequest::SetSampleRate(None));
                }
                set_sound_choice_index(state, SubRowId::AudioSampleRate, rate_choice);
                action = Some(ThemeEffect::None);
            }
            SubRowId::AudioOutputMode => {
                let mode = AudioOutputModeChoice::from_choice(new_index);
                state.audio_options.output_mode = mode;
                queue_audio(state, AudioRequest::SetOutputMode(mode));
                action = Some(ThemeEffect::None);
                #[cfg(target_os = "linux")]
                set_sound_choice_index(state, SubRowId::AlsaExclusive, 0);
            }
            #[cfg(target_os = "linux")]
            SubRowId::LinuxAudioBackend => {
                let backend_name =
                    linux_audio_backend_name_from_choice(state, new_index).to_owned();
                state.audio_options.selected_backend_name = backend_name.clone();
                queue_audio(state, AudioRequest::SetOutputBackend(backend_name.clone()));
                if backend_name.eq_ignore_ascii_case("ALSA") {
                    let exclusive_index = state.audio_options.output_mode.exclusive_choice_index();
                    set_sound_choice_index(state, SubRowId::AlsaExclusive, exclusive_index);
                } else {
                    if state.audio_options.output_mode == AudioOutputModeChoice::Exclusive {
                        let mode = selected_audio_output_mode(state);
                        state.audio_options.output_mode = mode;
                        queue_audio(state, AudioRequest::SetOutputMode(mode));
                    }
                    set_sound_choice_index(state, SubRowId::AlsaExclusive, 0);
                }
                action = Some(ThemeEffect::None);
            }
            #[cfg(target_os = "linux")]
            SubRowId::AlsaExclusive => {
                let mode = selected_audio_output_mode(state).with_exclusive(new_index == 1);
                state.audio_options.output_mode = mode;
                queue_audio(state, AudioRequest::SetOutputMode(mode));
                action = Some(ThemeEffect::None);
            }
            SubRowId::AudioSampleRate => {
                let rate = sample_rate_from_choice(state, new_index);
                state.audio_options.sample_rate_hz = rate;
                queue_audio(state, AudioRequest::SetSampleRate(rate));
                action = Some(ThemeEffect::None);
            }
            SubRowId::MineSounds => {
                queue_audio(state, AudioRequest::SetMineHitSound(new_index == 1));
                action = Some(ThemeEffect::None);
            }
            SubRowId::RateModPreservesPitch => {
                let enabled = new_index == 1;
                state.audio_options.preserve_pitch = enabled;
                queue_audio(state, AudioRequest::SetPreservePitch(enabled));
                action = Some(ThemeEffect::None);
            }
            SubRowId::ReplayGain => {
                let enabled = new_index == 1;
                state.audio_options.replay_gain = enabled;
                queue_audio(state, AudioRequest::SetReplayGain(enabled));
                action = Some(ThemeEffect::None);
            }
            _ => {}
        }
    } else if matches!(kind, SubmenuKind::SelectMusic) {
        let row = &rows[row_index];
        let request = match row.id {
            SubRowId::ShowBanners => crate::SimplyLoveSelectMusicConfigRequest::ShowBanners(
                yes_no_from_choice(new_index),
            ),
            SubRowId::ShowVideoBanners => {
                crate::SimplyLoveSelectMusicConfigRequest::ShowVideoBanners(yes_no_from_choice(
                    new_index,
                ))
            }
            SubRowId::ShowBreakdown => crate::SimplyLoveSelectMusicConfigRequest::ShowBreakdown(
                yes_no_from_choice(new_index),
            ),
            SubRowId::BreakdownStyle => crate::SimplyLoveSelectMusicConfigRequest::BreakdownStyle(
                breakdown_style_from_choice(new_index),
            ),
            SubRowId::ShowNativeLanguage => {
                crate::SimplyLoveSelectMusicConfigRequest::TranslatedTitles(
                    translated_titles_from_choice(new_index),
                )
            }
            SubRowId::MusicWheelSpeed => {
                crate::SimplyLoveSelectMusicConfigRequest::WheelSwitchSpeed(
                    music_wheel_scroll_speed_from_choice(new_index),
                )
            }
            SubRowId::MusicWheelStyle => crate::SimplyLoveSelectMusicConfigRequest::WheelStyle(
                select_music_wheel_style_from_choice(new_index),
            ),
            SubRowId::DifficultyColors => {
                crate::SimplyLoveSelectMusicConfigRequest::DifficultyColors(
                    select_music_difficulty_color_scheme_from_choice(new_index),
                )
            }
            SubRowId::HideInactiveSeries => {
                crate::SimplyLoveSelectMusicConfigRequest::HideInactiveSeries(yes_no_from_choice(
                    new_index,
                ))
            }
            SubRowId::DefaultSort => crate::SimplyLoveSelectMusicConfigRequest::DefaultSort(
                select_music_default_sort_from_choice(new_index),
            ),
            SubRowId::SeriesSource => crate::SimplyLoveSelectMusicConfigRequest::SeriesSource(
                select_music_series_source_from_choice(new_index),
            ),
            SubRowId::SongSelectBg => {
                crate::SimplyLoveSelectMusicConfigRequest::SongSelectBackground(
                    select_music_song_select_bg_mode_from_choice(new_index),
                )
            }
            SubRowId::SwitchProfile => {
                crate::SimplyLoveSelectMusicConfigRequest::AllowProfileSwitch(yes_no_from_choice(
                    new_index,
                ))
            }
            SubRowId::ShowCdTitles => crate::SimplyLoveSelectMusicConfigRequest::ShowCdTitles(
                yes_no_from_choice(new_index),
            ),
            SubRowId::ShowWheelGrades => {
                crate::SimplyLoveSelectMusicConfigRequest::ShowWheelGrades(yes_no_from_choice(
                    new_index,
                ))
            }
            SubRowId::ShowWheelLamps => crate::SimplyLoveSelectMusicConfigRequest::ShowWheelLamps(
                yes_no_from_choice(new_index),
            ),
            SubRowId::ItlRank => crate::SimplyLoveSelectMusicConfigRequest::ItlRankMode(
                select_music_itl_rank_mode_from_choice(new_index),
            ),
            SubRowId::WheelScores => crate::SimplyLoveSelectMusicConfigRequest::WheelScoreMode(
                select_music_wheel_score_mode_from_choice(new_index),
            ),
            SubRowId::WheelScoreType => crate::SimplyLoveSelectMusicConfigRequest::WheelScoreType(
                select_music_wheel_score_type_from_choice(new_index),
            ),
            SubRowId::WheelShowFails => crate::SimplyLoveSelectMusicConfigRequest::WheelShowFails(
                yes_no_from_choice(new_index),
            ),
            SubRowId::WheelItlPoints => crate::SimplyLoveSelectMusicConfigRequest::WheelItlPoints(
                yes_no_from_choice(new_index),
            ),
            SubRowId::ShowGolfPars => {
                crate::SimplyLoveSelectMusicConfigRequest::ShowGolfPars(new_index == 1)
            }
            SubRowId::NewPackBadge => crate::SimplyLoveSelectMusicConfigRequest::NewPackMode(
                select_music_new_pack_mode_from_choice(new_index),
            ),
            SubRowId::FolderStats => crate::SimplyLoveSelectMusicConfigRequest::ShowFolderStats(
                yes_no_from_choice(new_index),
            ),
            SubRowId::ShowPatternInfo => {
                crate::SimplyLoveSelectMusicConfigRequest::PatternInfoMode(
                    select_music_pattern_info_mode_from_choice(new_index),
                )
            }
            SubRowId::StepArtistBox => {
                crate::SimplyLoveSelectMusicConfigRequest::StepArtistBoxMode(
                    select_music_step_artist_box_mode_from_choice(new_index),
                )
            }
            SubRowId::MusicPreviews => crate::SimplyLoveSelectMusicConfigRequest::ShowPreviews(
                yes_no_from_choice(new_index),
            ),
            SubRowId::PreviewMarker => {
                crate::SimplyLoveSelectMusicConfigRequest::ShowPreviewMarker(yes_no_from_choice(
                    new_index,
                ))
            }
            SubRowId::LoopMusic => {
                crate::SimplyLoveSelectMusicConfigRequest::PreviewLoop(new_index == 1)
            }
            SubRowId::PreviewStartsImmediately => {
                crate::SimplyLoveSelectMusicConfigRequest::PreviewStartsImmediately(
                    yes_no_from_choice(new_index),
                )
            }
            SubRowId::ShowGameplayTimer => {
                crate::SimplyLoveSelectMusicConfigRequest::ShowGameplayTimer(yes_no_from_choice(
                    new_index,
                ))
            }
            SubRowId::ShowStageDisplay => {
                crate::SimplyLoveSelectMusicConfigRequest::ShowStageDisplay(yes_no_from_choice(
                    new_index,
                ))
            }
            SubRowId::ShowGsBox => crate::SimplyLoveSelectMusicConfigRequest::ShowScorebox(
                yes_no_from_choice(new_index),
            ),
            SubRowId::GsBoxPlacement => {
                crate::SimplyLoveSelectMusicConfigRequest::ScoreboxPlacement(
                    select_music_scorebox_placement_from_choice(new_index),
                )
            }
            SubRowId::GsBoxEventsFirst => {
                crate::SimplyLoveSelectMusicConfigRequest::ScoreboxEventsFirst(
                    yes_no_from_choice(new_index),
                )
            }
            _ => return None,
        };
        action = Some(select_music_config_effect(request));
    } else if matches!(kind, SubmenuKind::Streaming) {
        let enabled = yes_no_from_choice(new_index);
        match rows[row_index].id {
            SubRowId::TwitchEnabled => state.twitch.enabled = enabled,
            SubRowId::TwitchBadges => state.twitch.show_badges = enabled,
            SubRowId::TwitchEmotes => state.twitch.show_emotes = enabled,
            SubRowId::TwitchGameplay => state.twitch.show_gameplay = enabled,
            _ => return None,
        }
        action = Some(twitch_effect(state));
    } else if matches!(kind, SubmenuKind::GrooveStats) {
        let row = &rows[row_index];
        let enabled = yes_no_from_choice(new_index);
        let request = match row.id {
            SubRowId::EnableGrooveStats => {
                crate::SimplyLoveOnlineConfigRequest::EnableGrooveStats(enabled)
            }
            SubRowId::ShowSrpgShop => crate::SimplyLoveOnlineConfigRequest::ShowSrpgShop(enabled),
            SubRowId::SrpgShopFolder => crate::SimplyLoveOnlineConfigRequest::SrpgShopFolder(
                srpg_shop_folder_from_index(new_index),
            ),
            SubRowId::EnableBoogieStats => {
                crate::SimplyLoveOnlineConfigRequest::EnableBoogieStats(enabled)
            }
            SubRowId::AutoPopulateScores => {
                crate::SimplyLoveOnlineConfigRequest::AutoPopulateScores(enabled)
            }
            SubRowId::AutoDownloadUnlocks => {
                crate::SimplyLoveOnlineConfigRequest::AutoDownloadUnlocks(enabled)
            }
            SubRowId::SeparateUnlocksByPlayer => {
                crate::SimplyLoveOnlineConfigRequest::SeparateUnlocksByPlayer(enabled)
            }
            SubRowId::GrooveStatsQrLogin => {
                crate::SimplyLoveOnlineConfigRequest::GrooveStatsQrLogin(
                    qr_login_policy_from_index(new_index),
                )
            }
            _ => return None,
        };
        let effect = online_config_effect(request);
        if row.id == SubRowId::EnableGrooveStats && !state.arrowcloud_regular_boards_set {
            let arrowcloud_enabled = arrowcloud_enabled(state);
            let arrowcloud = &mut state.sub[SubmenuKind::ArrowCloud];
            if enabled && arrowcloud_enabled {
                // GrooveStats turned on after ArrowCloud: the config keeps the
                // regular boards on, so the row stops following GrooveStats.
                state.arrowcloud_regular_boards_set = true;
            } else {
                // An unset ArrowCloud Regular Boards follows GrooveStats; keep
                // its row showing what the scorebox will do.
                for indices in [&mut arrowcloud.choice_indices, &mut arrowcloud.cursor_indices] {
                    if let Some(index) = get_choice_by_id_mut(
                        indices,
                        ARROWCLOUD_OPTIONS_ROWS,
                        SubRowId::ArrowCloudRegularBoards,
                    ) {
                        *index =
                            yes_no_choice_index(arrowcloud_regular_boards_shown(None, enabled));
                    }
                }
            }
        }
        if matches!(
            row.id,
            SubRowId::EnableGrooveStats | SubRowId::EnableBoogieStats
        ) {
            queue_online_reinitialize(state);
        }
        action = Some(effect);
    } else if matches!(kind, SubmenuKind::ArrowCloud) {
        let row = &rows[row_index];
        let enabled = yes_no_from_choice(new_index);
        let request = match row.id {
            SubRowId::EnableArrowCloud => {
                crate::SimplyLoveOnlineConfigRequest::EnableArrowCloud(enabled)
            }
            SubRowId::EnableHardTechArena => {
                crate::SimplyLoveOnlineConfigRequest::EnableHardTechArena(enabled)
            }
            SubRowId::EnableGolf => {
                let select_music = &mut state.sub[SubmenuKind::SelectMusic];
                for indices in [
                    &mut select_music.choice_indices,
                    &mut select_music.cursor_indices,
                ] {
                    // Mirror the shell: enabling golf defaults the wheel par
                    // badges on, so the switch has a visible effect right away.
                    if enabled
                        && let Some(index) = get_choice_by_id_mut(
                            indices,
                            SELECT_MUSIC_OPTIONS_ROWS,
                            SubRowId::ShowGolfPars,
                        )
                    {
                        *index = 1;
                    }
                }
                crate::SimplyLoveOnlineConfigRequest::EnableGolf(enabled)
            }
            SubRowId::ArrowCloudRegularBoards => {
                state.arrowcloud_regular_boards_set = true;
                crate::SimplyLoveOnlineConfigRequest::ArrowCloudRegularBoards(enabled)
            }
            SubRowId::ArrowCloudEventBoards => {
                crate::SimplyLoveOnlineConfigRequest::ArrowCloudEventBoards(enabled)
            }
            SubRowId::ArrowCloudSubmitFails => {
                crate::SimplyLoveOnlineConfigRequest::SubmitArrowCloudFails(enabled)
            }
            SubRowId::ArrowCloudResultDialogs => {
                crate::SimplyLoveOnlineConfigRequest::ShowArrowCloudResultDialogs(enabled)
            }
            SubRowId::ArrowCloudQrLogin => crate::SimplyLoveOnlineConfigRequest::ArrowCloudQrLogin(
                qr_login_policy_from_index(new_index),
            ),
            SubRowId::RequestlineEnabled => {
                state.requestline.enabled = enabled;
                crate::SimplyLoveOnlineConfigRequest::Requestline(state.requestline)
            }
            SubRowId::RequestlineSide => {
                state.requestline.side = requestline_side_from_index(new_index);
                crate::SimplyLoveOnlineConfigRequest::Requestline(state.requestline)
            }
            SubRowId::RequestlineSound => {
                state.requestline.sound = requestline_sound_from_index(new_index);
                crate::SimplyLoveOnlineConfigRequest::Requestline(state.requestline)
            }
            SubRowId::RequestlineSoundTiming => {
                state.requestline.sound_timing = requestline_timing_from_index(new_index);
                crate::SimplyLoveOnlineConfigRequest::Requestline(state.requestline)
            }
            SubRowId::RequestlinePopupIcon => {
                state.requestline.visual = requestline_popup_icon_from_index(new_index);
                crate::SimplyLoveOnlineConfigRequest::Requestline(state.requestline)
            }
            SubRowId::RequestlinePopupTiming => {
                state.requestline.popup_timing = requestline_timing_from_index(new_index);
                crate::SimplyLoveOnlineConfigRequest::Requestline(state.requestline)
            }
            SubRowId::RequestlinePopupCorner => {
                state.requestline.corner = requestline_popup_corner_from_index(new_index);
                crate::SimplyLoveOnlineConfigRequest::Requestline(state.requestline)
            }
            _ => return None,
        };
        let effect = online_config_effect(request);
        if row.id == SubRowId::EnableArrowCloud {
            // Turning ArrowCloud on settles Regular Boards at the value the
            // row already shows, so it stops following GrooveStats.
            if enabled {
                state.arrowcloud_regular_boards_set = true;
            }
            queue_online_reinitialize(state);
        }
        action = Some(effect);
    } else if matches!(kind, SubmenuKind::OnlineScoring) {
        if rows[row_index].id == SubRowId::ShareRips {
            action = Some(online_config_effect(
                crate::SimplyLoveOnlineConfigRequest::ShareRips(yes_no_from_choice(new_index)),
            ));
        }
    } else if matches!(kind, SubmenuKind::ScoreImport) {
        let row = &rows[row_index];
        if row.id == SubRowId::ScoreImportEndpoint {
            refresh_score_import_profile_options(state);
        }
    }
    clear_render_cache(state);
    action
}

