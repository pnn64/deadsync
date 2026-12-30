use super::*;

#[inline(always)]
pub(super) fn music_wheel_settle_offset(state: &mut State, dt: f32) {
    if dt <= 0.0 || state.wheel_offset_from_selection == 0.0 {
        return;
    }
    let off = state.wheel_offset_from_selection;
    let speed = MUSIC_WHEEL_SETTLE_MIN_SPEED + off.abs() / MUSIC_WHEEL_SWITCH_SECONDS;
    if off > 0.0 {
        state.wheel_offset_from_selection = speed.mul_add(-dt, off).max(0.0);
    } else {
        state.wheel_offset_from_selection = speed.mul_add(dt, off).min(0.0);
    }
}

#[inline(always)]
pub(super) fn music_wheel_hold_spin_speed(state: &State) -> f32 {
    let configured = state.context.policy.music_wheel_switch_speed;
    if configured == 0 {
        MUSIC_WHEEL_HOLD_SPIN_SPEED_DEFAULT
    } else {
        f32::from(configured.max(1))
    }
}

#[inline(always)]
pub(super) fn music_wheel_change(state: &mut State, dist: isize) {
    if dist == 0 {
        return;
    }
    let len = state.entries.len();
    if len == 0 {
        state.selected_index = 0;
        state.wheel_offset_from_selection = 0.0;
        state.time_since_selection_change = 0.0;
        return;
    }
    let previous_index = state.selected_index;
    if dist > 0 {
        state.selected_index = (state.selected_index + 1) % len;
        state.wheel_offset_from_selection += 1.0;
    } else {
        state.selected_index = (state.selected_index + len - 1) % len;
        state.wheel_offset_from_selection -= 1.0;
    }
    state.time_since_selection_change = 0.0;
    if state.selected_index != previous_index {
        if !course_selection_matches(state) {
            sync_course_selection(state);
        }
    }
}

#[inline(always)]
pub(super) fn music_wheel_update_hold_scroll(state: &mut State, dt: f32, dir: NavDirection) {
    if dt <= 0.0 {
        return;
    }
    let moving = match dir {
        NavDirection::Left => -1.0,
        NavDirection::Right => 1.0,
    };
    let hold_spin_speed = music_wheel_hold_spin_speed(state);
    state.wheel_offset_from_selection =
        (hold_spin_speed * moving).mul_add(-dt, state.wheel_offset_from_selection);
    state.wheel_offset_from_selection = state.wheel_offset_from_selection.clamp(-1.0, 1.0);

    let off = state.wheel_offset_from_selection;
    let passed = (moving < 0.0 && off >= 0.0) || (moving > 0.0 && off <= 0.0);
    if passed {
        music_wheel_change(state, if moving < 0.0 { -1 } else { 1 });
    }
}

pub(super) fn handle_wheel_dir(state: &mut State, dir: PadDir, pressed: bool, ts: Instant) -> ThemeEffect {
    match (dir, pressed) {
        (PadDir::Left, true) => {
            if state.nav_key_held_direction == Some(NavDirection::Left) {
                return ThemeEffect::None;
            }
            music_wheel_change(state, -1);
            state.nav_key_held_direction = Some(NavDirection::Left);
            state.nav_key_held_since = Some(ts);
        }
        (PadDir::Right, true) => {
            if state.nav_key_held_direction == Some(NavDirection::Right) {
                return ThemeEffect::None;
            }
            music_wheel_change(state, 1);
            state.nav_key_held_direction = Some(NavDirection::Right);
            state.nav_key_held_since = Some(ts);
        }
        (PadDir::Left, false) => {
            if state.nav_key_held_direction == Some(NavDirection::Left) {
                let moving_started = state
                    .nav_key_held_since
                    .is_some_and(|t| ts.duration_since(t) >= NAV_INITIAL_HOLD_DELAY);
                if moving_started
                    && state.wheel_offset_from_selection.abs() < MUSIC_WHEEL_STOP_SPINDOWN_THRESHOLD
                {
                    music_wheel_change(state, -1);
                }
                state.nav_key_held_direction = None;
                state.nav_key_held_since = None;
            }
        }
        (PadDir::Right, false) => {
            if state.nav_key_held_direction == Some(NavDirection::Right) {
                let moving_started = state
                    .nav_key_held_since
                    .is_some_and(|t| ts.duration_since(t) >= NAV_INITIAL_HOLD_DELAY);
                if moving_started
                    && state.wheel_offset_from_selection.abs() < MUSIC_WHEEL_STOP_SPINDOWN_THRESHOLD
                {
                    music_wheel_change(state, 1);
                }
                state.nav_key_held_direction = None;
                state.nav_key_held_since = None;
            }
        }
        _ => {}
    }
    ThemeEffect::None
}

pub(super) fn handle_rating_dir(
    state: &mut State,
    side: profile_data::PlayerSide,
    dir: PadDir,
    pressed: bool,
    timestamp: Instant,
) -> ThemeEffect {
    if !pressed || !matches!(dir, PadDir::Up | PadDir::Down) {
        return ThemeEffect::None;
    }
    let (last_dir, last_time) = match side {
        profile_data::PlayerSide::P1 => (
            &mut state.last_rating_nav_dir_p1,
            &mut state.last_rating_nav_time_p1,
        ),
        profile_data::PlayerSide::P2 => (
            &mut state.last_rating_nav_dir_p2,
            &mut state.last_rating_nav_time_p2,
        ),
    };
    if *last_dir != Some(dir)
        || last_time.is_none_or(|t| timestamp.duration_since(t) >= DOUBLE_TAP_WINDOW)
    {
        *last_dir = Some(dir);
        *last_time = Some(timestamp);
        return ThemeEffect::None;
    }
    *last_dir = None;
    *last_time = None;

    let Some(meta) = selected_course_meta(state) else {
        return ThemeEffect::None;
    };
    let available = meta.ratings.iter().filter(|r| r.is_some()).count();
    if available <= 1 {
        return ThemeEffect::None;
    }
    let current = selected_course_rating_index(state);
    let next = match dir {
        PadDir::Up => (0..current).rev().find(|&idx| meta.ratings[idx].is_some()),
        PadDir::Down => {
            ((current + 1)..meta.ratings.len()).find(|&idx| meta.ratings[idx].is_some())
        }
        _ => None,
    };
    if let Some(next) = next {
        set_selected_course_rating_index(state, next);
        return sfx(if matches!(dir, PadDir::Up) {
            "assets/sounds/easier.ogg"
        } else {
            "assets/sounds/harder.ogg"
        });
    }
    ThemeEffect::None
}

#[inline(always)]
pub(super) const fn clear_wheel_hold(state: &mut State) {
    state.nav_key_held_direction = None;
    state.nav_key_held_since = None;
}

#[inline(always)]
pub(super) fn selected_course_has_multiple_ratings(state: &State) -> bool {
    selected_course_meta(state)
        .map(|meta| meta.ratings.iter().filter(|r| r.is_some()).count() > 1)
        .unwrap_or(false)
}

pub(super) fn shift_selected_course_rating(state: &mut State, delta: isize) -> Option<&'static str> {
    if delta == 0 {
        return None;
    }
    let Some(meta) = selected_course_meta(state) else {
        return None;
    };
    let available = meta.ratings.iter().filter(|r| r.is_some()).count();
    if available <= 1 {
        return None;
    }
    let current = selected_course_rating_index(state);
    let next = if delta < 0 {
        (0..current).rev().find(|&idx| meta.ratings[idx].is_some())
    } else {
        ((current + 1)..meta.ratings.len()).find(|&idx| meta.ratings[idx].is_some())
    };
    let Some(next) = next else {
        return None;
    };
    set_selected_course_rating_index(state, next);
    Some(if delta < 0 {
        "assets/sounds/easier.ogg"
    } else {
        "assets/sounds/harder.ogg"
    })
}

pub(super) fn append_rating_cancel_sounds(effects: &mut Vec<ThemeEffect>, undo_sound: Option<&'static str>) {
    let start_len = effects.len();
    if let Some(path) = undo_sound {
        effects.push(sfx(path));
    }
    effects.push(sfx("assets/sounds/change.ogg"));
    debug_assert!(matches!(effects.len() - start_len, 1 | 2));
}

pub fn handle_confirm(state: &mut State) -> ThemeEffect {
    if state.launch_prompt != StageLaunchPrompt::Hidden {
        return ThemeEffect::None;
    }
    if state.entries.is_empty() {
        return sfx("assets/sounds/expand.ogg");
    }
    state.nav_key_held_direction = None;
    state.nav_key_held_since = None;
    state.menu_lr_undo = 0;
    state.three_key_focus = ThreeKeyFocus::Wheel;

    let Some(selection) = selected_course_choice(state).and_then(|choice| state.catalog.confirm(choice))
    else {
        return ThemeEffect::None;
    };
    sfx_then(
        "assets/sounds/start.ogg",
        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::CourseLaunch(
            StageLaunchRequest::Confirm(selection),
        )),
    )
}

pub fn handle_input(state: &mut State, ev: &InputEvent, effects: &mut Vec<ThemeEffect>) {
    let start_len = effects.len();
    handle_input_impl(state, ev, effects).append_to(effects);
    debug_assert!(effects.len() - start_len <= 2);
}

pub(super) fn handle_input_impl(
    state: &mut State,
    ev: &InputEvent,
    effects: &mut Vec<ThemeEffect>,
) -> ThemeEffect {
    let dedicated_three_key_nav = state.context.policy.dedicated_three_key_nav;
    let three_key_action = screen_input::three_key_menu_action_enabled(
        &mut state.menu_lr_chord,
        ev,
        dedicated_three_key_nav,
    );
    if dedicated_three_key_nav && matches!(state.three_key_focus, ThreeKeyFocus::Wheel) {
        match ev.action {
            VirtualAction::p1_left
            | VirtualAction::p1_menu_left
            | VirtualAction::p2_left
            | VirtualAction::p2_menu_left
                if !ev.pressed =>
            {
                state.menu_lr_undo = 0;
                return handle_wheel_dir(state, PadDir::Left, false, ev.timestamp);
            }
            VirtualAction::p1_right
            | VirtualAction::p1_menu_right
            | VirtualAction::p2_right
            | VirtualAction::p2_menu_right
                if !ev.pressed =>
            {
                state.menu_lr_undo = 0;
                return handle_wheel_dir(state, PadDir::Right, false, ev.timestamp);
            }
            _ => {}
        }
    }
    if state.exit_prompt != ExitPromptState::None {
        if let Some((_, nav)) = three_key_action {
            return match nav {
                screen_input::ThreeKeyMenuAction::Prev | screen_input::ThreeKeyMenuAction::Next => {
                    let ExitPromptState::Active {
                        active_choice,
                        switch_from,
                        switch_elapsed,
                        ..
                    } = &mut state.exit_prompt
                    else {
                        return ThemeEffect::None;
                    };
                    let prev = *active_choice;
                    *active_choice = 1 - prev;
                    *switch_from = Some(prev);
                    *switch_elapsed = 0.0;
                    sfx("assets/sounds/change.ogg")
                }
                screen_input::ThreeKeyMenuAction::Cancel => {
                    state.exit_prompt = ExitPromptState::None;
                    sfx("assets/sounds/start.ogg")
                }
                screen_input::ThreeKeyMenuAction::Confirm => {
                    let ExitPromptState::Active { active_choice, .. } = state.exit_prompt else {
                        return ThemeEffect::None;
                    };
                    state.exit_prompt = ExitPromptState::None;
                    if active_choice == 1 {
                        effects.extend([
                            sfx("assets/sounds/start.ogg"),
                            ThemeEffect::Navigate(Screen::Menu),
                        ]);
                        ThemeEffect::None
                    } else {
                        sfx("assets/sounds/start.ogg")
                    }
                }
            };
        }
        return handle_exit_prompt_input(state, ev, effects);
    }

    if state.launch_prompt != StageLaunchPrompt::Hidden {
        let start_pressed = matches!(
            three_key_action,
            Some((_, screen_input::ThreeKeyMenuAction::Confirm))
        ) || (ev.pressed
            && matches!(ev.action, VirtualAction::p1_start | VirtualAction::p2_start));
        if start_pressed && state.launch_prompt == StageLaunchPrompt::OfferOptions {
            effects.push(sfx("assets/sounds/start.ogg"));
            return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::CourseLaunch(
                StageLaunchRequest::PlayerOptions,
            ));
        }
        return ThemeEffect::None;
    }

    if dedicated_three_key_nav && let Some((_, nav)) = three_key_action {
        return match nav {
            screen_input::ThreeKeyMenuAction::Prev => {
                if matches!(state.three_key_focus, ThreeKeyFocus::Rating) {
                    let sound = shift_selected_course_rating(state, -1);
                    state.menu_lr_undo = if sound.is_some() { 1 } else { 0 };
                    sound.map(sfx).unwrap_or(ThemeEffect::None)
                } else {
                    state.menu_lr_undo = 1;
                    handle_wheel_dir(state, PadDir::Left, true, ev.timestamp)
                }
            }
            screen_input::ThreeKeyMenuAction::Next => {
                if matches!(state.three_key_focus, ThreeKeyFocus::Rating) {
                    let sound = shift_selected_course_rating(state, 1);
                    state.menu_lr_undo = if sound.is_some() { -1 } else { 0 };
                    sound.map(sfx).unwrap_or(ThemeEffect::None)
                } else {
                    state.menu_lr_undo = -1;
                    handle_wheel_dir(state, PadDir::Right, true, ev.timestamp)
                }
            }
            screen_input::ThreeKeyMenuAction::Confirm => {
                state.menu_lr_undo = 0;
                if matches!(state.three_key_focus, ThreeKeyFocus::Wheel)
                    && selected_course_has_multiple_ratings(state)
                {
                    clear_wheel_hold(state);
                    state.three_key_focus = ThreeKeyFocus::Rating;
                    sfx("assets/sounds/start.ogg")
                } else {
                    state.three_key_focus = ThreeKeyFocus::Wheel;
                    handle_confirm(state)
                }
            }
            screen_input::ThreeKeyMenuAction::Cancel => {
                if matches!(state.three_key_focus, ThreeKeyFocus::Rating) {
                    let undo_sound = if state.menu_lr_undo != 0 {
                        shift_selected_course_rating(state, -(state.menu_lr_undo as isize))
                    } else {
                        None
                    };
                    if state.menu_lr_undo != 0 {
                        state.menu_lr_undo = 0;
                    }
                    state.three_key_focus = ThreeKeyFocus::Wheel;
                    append_rating_cancel_sounds(effects, undo_sound);
                    ThemeEffect::None
                } else {
                    if state.menu_lr_undo != 0 {
                        music_wheel_change(state, state.menu_lr_undo as isize);
                        state.menu_lr_undo = 0;
                    }
                    clear_wheel_hold(state);
                    begin_exit_prompt(state);
                    ThemeEffect::None
                }
            }
        };
    }

    let play_style = state.context.play_style;
    if play_style.is_versus() {
        return match ev.action {
            VirtualAction::p1_left | VirtualAction::p1_menu_left => {
                handle_wheel_dir(state, PadDir::Left, ev.pressed, ev.timestamp)
            }
            VirtualAction::p1_right | VirtualAction::p1_menu_right => {
                handle_wheel_dir(state, PadDir::Right, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_left | VirtualAction::p2_menu_left => {
                handle_wheel_dir(state, PadDir::Left, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_right | VirtualAction::p2_menu_right => {
                handle_wheel_dir(state, PadDir::Right, ev.pressed, ev.timestamp)
            }
            VirtualAction::p1_up | VirtualAction::p1_menu_up => handle_rating_dir(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Up,
                ev.pressed,
                ev.timestamp,
            ),
            VirtualAction::p2_up | VirtualAction::p2_menu_up => handle_rating_dir(
                state,
                profile_data::PlayerSide::P2,
                PadDir::Up,
                ev.pressed,
                ev.timestamp,
            ),
            VirtualAction::p1_down | VirtualAction::p1_menu_down => handle_rating_dir(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Down,
                ev.pressed,
                ev.timestamp,
            ),
            VirtualAction::p2_down | VirtualAction::p2_menu_down => handle_rating_dir(
                state,
                profile_data::PlayerSide::P2,
                PadDir::Down,
                ev.pressed,
                ev.timestamp,
            ),
            VirtualAction::p1_start | VirtualAction::p2_start if ev.pressed => {
                handle_confirm(state)
            }
            VirtualAction::p1_back | VirtualAction::p2_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        };
    }

    match state.context.player_side {
        profile_data::PlayerSide::P1 => match ev.action {
            VirtualAction::p1_left | VirtualAction::p1_menu_left => {
                handle_wheel_dir(state, PadDir::Left, ev.pressed, ev.timestamp)
            }
            VirtualAction::p1_right | VirtualAction::p1_menu_right => {
                handle_wheel_dir(state, PadDir::Right, ev.pressed, ev.timestamp)
            }
            VirtualAction::p1_up | VirtualAction::p1_menu_up => handle_rating_dir(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Up,
                ev.pressed,
                ev.timestamp,
            ),
            VirtualAction::p1_down | VirtualAction::p1_menu_down => handle_rating_dir(
                state,
                profile_data::PlayerSide::P1,
                PadDir::Down,
                ev.pressed,
                ev.timestamp,
            ),
            VirtualAction::p1_start if ev.pressed => handle_confirm(state),
            VirtualAction::p1_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        },
        profile_data::PlayerSide::P2 => match ev.action {
            VirtualAction::p2_left | VirtualAction::p2_menu_left => {
                handle_wheel_dir(state, PadDir::Left, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_right | VirtualAction::p2_menu_right => {
                handle_wheel_dir(state, PadDir::Right, ev.pressed, ev.timestamp)
            }
            VirtualAction::p2_up | VirtualAction::p2_menu_up => handle_rating_dir(
                state,
                profile_data::PlayerSide::P2,
                PadDir::Up,
                ev.pressed,
                ev.timestamp,
            ),
            VirtualAction::p2_down | VirtualAction::p2_menu_down => handle_rating_dir(
                state,
                profile_data::PlayerSide::P2,
                PadDir::Down,
                ev.pressed,
                ev.timestamp,
            ),
            VirtualAction::p2_start if ev.pressed => handle_confirm(state),
            VirtualAction::p2_back if ev.pressed => {
                begin_exit_prompt(state);
                ThemeEffect::None
            }
            _ => ThemeEffect::None,
        },
    }
}

pub fn update(state: &mut State, dt: f32, effects: &mut Vec<ThemeEffect>) {
    let start_len = effects.len();
    update_impl(state, dt, effects);
    debug_assert!(effects.len() - start_len <= 1);
}

pub(super) fn update_impl(state: &mut State, dt: f32, effects: &mut Vec<ThemeEffect>) {
    state.labels.sync();
    let dt = dt.max(0.0);

    if state.launch_prompt != StageLaunchPrompt::Hidden {
        return;
    }

    if let ExitPromptState::Active {
        elapsed,
        switch_from,
        switch_elapsed,
        ..
    } = &mut state.exit_prompt
    {
        *elapsed += dt;
        if switch_from.is_some() {
            *switch_elapsed += dt;
            if *switch_elapsed >= SL_EXIT_PROMPT_CHOICE_TWEEN_SECONDS {
                *switch_from = None;
                *switch_elapsed = 0.0;
            }
        }
    }

    state.selection_animation_timer += dt;
    state.time_since_selection_change += dt;

    let now = Instant::now();
    let moving = state
        .nav_key_held_since
        .is_some_and(|t| now.duration_since(t) >= NAV_INITIAL_HOLD_DELAY);
    if moving {
        match state.nav_key_held_direction.clone() {
            Some(dir) => music_wheel_update_hold_scroll(state, dt, dir),
            None => music_wheel_settle_offset(state, dt),
        }
    } else {
        music_wheel_settle_offset(state, dt);
    }

    let selection_changed = state.selected_index != state.prev_selected_index;
    if selection_changed {
        state.prev_selected_index = state.selected_index;
        state.time_since_selection_change = 0.0;
        state.menu_lr_undo = 0;
        state.three_key_focus = ThreeKeyFocus::Wheel;
        state.last_rating_nav_dir_p1 = None;
        state.last_rating_nav_time_p1 = None;
        state.last_rating_nav_dir_p2 = None;
        state.last_rating_nav_time_p2 = None;
        if !course_selection_matches(state) {
            sync_course_selection(state);
        }
    }

    if state.time_since_selection_change >= BANNER_UPDATE_DELAY_SECONDS {
        let banner = selected_banner_path(state);
        let last_banner = state
            .last_requested_banner_source
            .as_ref()
            .and_then(BannerSource::path);
        if banner != last_banner {
            let request_path = banner.map(Path::to_path_buf);
            let retained_source = selected_banner_source(state);
            state.last_requested_banner_source = retained_source;
            state.banner_high_quality_requested = false;
            effects.push(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Media(crate::SimplyLoveMediaRequest::Banner(
                    request_path,
                )),
            ));
            return;
        }
        if banner.is_some()
            && !state.banner_high_quality_requested
            && state.nav_key_held_direction.is_none()
            && state.wheel_offset_from_selection.abs() < 0.0001
        {
            let request_path = banner.map(Path::to_path_buf);
            state.banner_high_quality_requested = true;
            effects.push(ThemeEffect::Runtime(
                crate::SimplyLoveRuntimeRequest::Media(crate::SimplyLoveMediaRequest::Banner(
                    request_path,
                )),
            ));
            return;
        }
    }

    if selection_changed {
        effects.push(sfx("assets/sounds/change.ogg"));
    }
}

#[must_use]
pub fn in_transition() -> (Vec<Actor>, f32) {
    transitions::fade_in_black(TRANSITION_IN_DURATION, 1100)
}

#[must_use]
pub fn out_transition() -> (Vec<Actor>, f32) {
    transitions::fade_out_black(TRANSITION_OUT_DURATION, 1200)
}

#[inline(always)]
pub fn trigger_immediate_refresh(state: &mut State) {
    rebuild_displayed_entries(state);
    state.time_since_selection_change = BANNER_UPDATE_DELAY_SECONDS;
    state.last_requested_banner_source = None;
    state.banner_high_quality_requested = false;
    state.exit_prompt = ExitPromptState::None;
}

pub fn sync_stage_launch_prompt(state: &mut State, prompt: StageLaunchPrompt) {
    state.launch_prompt = prompt;
}

#[inline(always)]
pub const fn allows_late_join(_state: &State) -> bool {
    true
}


#[inline(always)]
pub(super) const fn begin_exit_prompt(state: &mut State) {
    state.exit_prompt = ExitPromptState::Active {
        elapsed: 0.0,
        active_choice: 0,
        switch_from: None,
        switch_elapsed: 0.0,
    };
    state.menu_lr_undo = 0;
    state.three_key_focus = ThreeKeyFocus::Wheel;
    state.nav_key_held_direction = None;
    state.nav_key_held_since = None;
}



pub(super) fn handle_exit_prompt_input(
    state: &mut State,
    ev: &InputEvent,
    effects: &mut Vec<ThemeEffect>,
) -> ThemeEffect {
    if !ev.pressed {
        return ThemeEffect::None;
    }
    let ExitPromptState::Active { active_choice, .. } = state.exit_prompt else {
        return ThemeEffect::None;
    };

    match ev.action {
        VirtualAction::p1_left
        | VirtualAction::p1_menu_left
        | VirtualAction::p1_right
        | VirtualAction::p1_menu_right
        | VirtualAction::p2_left
        | VirtualAction::p2_menu_left
        | VirtualAction::p2_right
        | VirtualAction::p2_menu_right => {
            let ExitPromptState::Active {
                active_choice,
                switch_from,
                switch_elapsed,
                ..
            } = &mut state.exit_prompt
            else {
                return ThemeEffect::None;
            };
            let prev = *active_choice;
            *active_choice = 1 - prev;
            *switch_from = Some(prev);
            *switch_elapsed = 0.0;
            sfx("assets/sounds/change.ogg")
        }

        VirtualAction::p1_back
        | VirtualAction::p2_back
        | VirtualAction::p1_select
        | VirtualAction::p2_select => {
            state.exit_prompt = ExitPromptState::None;
            sfx("assets/sounds/start.ogg")
        }

        VirtualAction::p1_start | VirtualAction::p2_start => {
            state.exit_prompt = ExitPromptState::None;
            if active_choice == 1 {
                effects.extend([
                    sfx("assets/sounds/start.ogg"),
                    ThemeEffect::Navigate(Screen::Menu),
                ]);
                ThemeEffect::None
            } else {
                sfx("assets/sounds/start.ogg")
            }
        }

        _ => ThemeEffect::None,
    }
}

