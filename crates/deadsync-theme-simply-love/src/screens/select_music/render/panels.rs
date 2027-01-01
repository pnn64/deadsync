use super::super::*;

pub(in crate::screens::select_music) fn step_artist_expanded(state: &State) -> bool {
    !state.session.play_style.is_versus()
        && matches!(
            state.policy.presentation.step_artist_box_mode,
            deadsync_config::theme::SelectMusicStepArtistBoxMode::Expanded
        )
}

pub(in crate::screens::select_music) fn chart_panel_width() -> f32 {
    if is_wide() { 286.0 } else { 276.0 }
}

pub(in crate::screens::select_music) fn chart_panel_center_x() -> f32 {
    screen_center_x() - 182.0 - if is_wide() { 5.0 } else { 0.0 }
}

pub(in crate::screens::select_music) fn chart_graph_left() -> f32 {
    0.5f32.mul_add(-chart_panel_width(), chart_panel_center_x())
}

pub(in crate::screens::select_music) fn single_pattern_panel_y(step_artist_expanded: bool, is_p2_single: bool) -> f32 {
    screen_center_y()
        + if step_artist_expanded {
            if is_p2_single { 28.0 } else { 120.0 }
        } else if is_p2_single {
            23.0
        } else {
            111.0
        }
}

pub(in crate::screens::select_music) fn steps_list_center() -> [f32; 2] {
    [screen_center_x() - 26.0, screen_center_y() + 67.0]
}

pub(in crate::screens::select_music) fn selected_difficulty_rows(
    state: &State,
) -> (
    [SelectMusicDifficultyRow<'_>; SELECT_MUSIC_DIFFICULTY_ROWS],
    [usize; MAX_PLAYERS],
) {
    let song = match state.entries.get(state.selected_index) {
        Some(MusicWheelEntry::Song(song)) => Some(song),
        _ => None,
    };
    difficulty_rows(state, song)
}

pub fn push_actors(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    stage_number: usize,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    actors.reserve(256);
    state.labels.borrow_mut().sync();
    let side = state.session.player_side;
    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, side);
    let is_p2_single = profile_data::is_single_p2_side(play_style, side);
    let is_versus = play_style.is_versus();
    let charts = immediate_selected_charts(state, play_style);
    let screen = PanelScreen::current(asset_manager);
    let selection = PanelSelection::new(state, charts);
    let panels = &mut *state.panels.borrow_mut();

    state.bg.push(
        actors,
        visual_style_bg::Params {
            active_color_index: state.active_color_index,
            backdrop_rgba: [0.0, 0.0, 0.0, 1.0],
            alpha_mul: 1.0,
            visual_policy: visual_policy.music_selection_background(),
        },
    );
    push_sl_select_music_bg_flash(actors, state.selection_animation_timer);

    push_header_panel(
        &mut panels.header,
        actors,
        state,
        asset_manager,
        screen,
        stage_number,
        visual_policy,
    );
    push_cdtitle(
        &mut panels.cdtitle_dims,
        actors,
        state,
        asset_manager,
        screen.textures_revision(),
    );
    push_music_rate_banner(actors, state.session.music_rate);
    if state.policy.media.show_folder_stats {
        panels.folder_stats.push(
            actors,
            FolderStatsInput {
                screen,
                selection,
                session: state.session,
                names: state
                    .profiles
                    .display_names
                    .each_ref()
                    .map(|name| address(&**name)),
                sort_mode: state.sort_mode,
                active_color_index: state.active_color_index,
                machine_font: state.policy.machine_font,
            },
            || (state.profiles.clone(), focused_song(state).cloned()),
            |actors, _| push_folder_stats(actors, state, asset_manager, charts),
            |(), _| {},
        );
    }
    push_chart_panels_panel(
        &mut panels.charts,
        actors,
        state,
        asset_manager,
        screen,
        selection,
        charts,
    );
    push_heart_rates(
        actors,
        state.heart_rate_view,
        state.session_elapsed,
        solo_side,
        is_versus,
        chart_panel_center_x(),
        chart_panel_width(),
        single_pattern_panel_y(step_artist_expanded(state), is_p2_single),
    );

    let selection_animation_beat = selection_anim_beat(state);
    let wheel_clock =
        music_wheel::PulseClock::at(state.selection_animation_timer, selection_animation_beat);
    push_steps_panel(&mut panels.steps, actors, state, screen, selection, &wheel_clock);
    push_wheel_slots_panel(
        &mut panels.wheel_slots,
        actors,
        state,
        screen,
        selection,
        selection_animation_beat,
        &wheel_clock,
    );
    push_sl_select_music_wheel_cascade_mask(actors, state.selection_animation_timer);
    push_scoreboxes(
        actors,
        state,
        charts,
        screen,
        &mut panels.scorebox_plans,
        &mut panels.scoreboxes,
    );
    push_difficulty_arrows(actors, state, selection_animation_beat);

    push_select_music_overlays(actors, state, asset_manager, visual_policy, true, None);
}

pub(in crate::screens::select_music) fn push_header_panel(
    panel: &mut Panel<HeaderInput, (SelectMusicProfileView, Arc<str>)>,
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    screen: PanelScreen,
    stage_number: usize,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
) {
    let presentation = state.policy.presentation;
    let profiles = &state.profiles;
    let chip = requests::chip(state);
    let banner = banner_texture_key(state);
    let input = HeaderInput {
        screen,
        visual_policy,
        session: state.session,
        names: profiles
            .display_names
            .each_ref()
            .map(|name| address(&**name)),
        avatars: profiles
            .avatar_texture_keys
            .each_ref()
            .map(|key| key.as_deref().map_or(0, address)),
        chip: chip.map(request_chip::RequestChip::at_rest),
        active_color_index: state.active_color_index,
        machine_font: state.policy.machine_font,
        timers: [
            Some(state.session_timer.second()),
            presentation
                .show_gameplay_timer
                .then(|| state.gameplay_timer.second()),
        ],
        stage_number: presentation.show_stage_display.then_some(stage_number),
        banner: address(&*banner),
    };
    panel.push(
        actors,
        input,
        || (profiles.clone(), Arc::clone(&banner)),
        |actors, _| {
            push_header(
                actors,
                state,
                asset_manager,
                stage_number,
                visual_policy,
                chip,
                &banner,
            );
        },
        |(), _| {},
    );
}

/// The bars, the pending-requests chip, the timers, the pads and the banner.
pub(in crate::screens::select_music) fn push_header(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    stage_number: usize,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
    chip: Option<request_chip::RequestChip>,
    banner: &Arc<str>,
) {
    let labels = state.labels.borrow();
    let presentation = state.policy.presentation;
    let players = std::array::from_fn(|idx| screen_bars::Player {
        joined: state.session.joined[idx],
        guest: state.session.guest[idx],
        display_name: &state.profiles.display_names[idx],
        avatar_texture_key: state.profiles.avatar_texture_keys[idx].as_deref(),
    });
    screen_bars::push(actors, labels.title.as_ref(), players, visual_policy);
    if let Some(chip) = chip {
        screen_bars::push_request_chip(
            actors,
            players,
            chip,
            color::simply_love_rgba(state.active_color_index),
            asset_manager,
        );
    }

    // Timer (zmod parity: optional gameplay timer to the right of session timer).
    actors.push(timers::build_session(
        &state.session_timer,
        state.policy.machine_font,
    ));
    if presentation.show_stage_display {
        actors.push(screen_bars::build_stage_display(
            stage_number,
            state.policy.machine_font,
        ));
    }
    if presentation.show_gameplay_timer {
        actors.push(timers::build_gameplay(
            &state.gameplay_timer,
            state.policy.machine_font,
        ));
    }

    // Pads
    {
        actors.push(mode_pads::build_label("DS", state.policy.machine_font));
        actors.extend(mode_pads::build(
            state.session.play_style,
            state.session.joined,
        ));
    }

    // Banner
    let [banner_zoom, banner_cx, banner_cy] = banner_layout();
    actors.push(shared_banner::sprite(
        Arc::clone(banner),
        banner_cx,
        banner_cy,
        BANNER_NATIVE_WIDTH,
        BANNER_NATIVE_HEIGHT,
        banner_zoom,
        51,
    ));
}

pub(in crate::screens::select_music) fn banner_layout() -> [f32; 3] {
    if is_wide() {
        [0.7655, screen_center_x() - 170.0, 96.0]
    } else {
        [0.75, screen_center_x() - 166.0, 96.0]
    }
}

pub(in crate::screens::select_music) fn push_cdtitle(
    cdtitle_dims: &mut CdTitleDimsCache,
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    asset_revision: u64,
) {
    let [banner_zoom, banner_cx, banner_cy] = banner_layout();
    if state.policy.media.show_cdtitles
        && let Some(cdtitle_key) = state.current_cdtitle_key.as_ref()
        && let Some((unscaled_zoom, total_frames)) =
            cdtitle_dims.resolve(asset_manager, asset_revision, cdtitle_key)
    {
        let cdtitle_x = CDTITLE_OFFSET_X.mul_add(banner_zoom, banner_cx);
        let cdtitle_y = CDTITLE_OFFSET_Y.mul_add(banner_zoom, banner_cy);
        let cdtitle_zoom = unscaled_zoom * banner_zoom;
        let cdtitle_rot =
            360.0 * (state.cdtitle_spin_elapsed / CDTITLE_SPIN_SECONDS).clamp(0.0, 1.0);
        let cdtitle_frame = if total_frames > 1 {
            ((state.cdtitle_anim_elapsed / CDTITLE_FRAME_DELAY_SECONDS)
                .floor()
                .max(0.0) as u32)
                % total_frames
        } else {
            0
        };
        actors.push(act!(sprite(cdtitle_key.clone()): align(0.5, 0.5): xy(cdtitle_x, cdtitle_y): zoom(cdtitle_zoom): rotationy(cdtitle_rot): setstate(cdtitle_frame): z(101)));
    }
}

pub(in crate::screens::select_music) fn push_music_rate_banner(actors: &mut Vec<Actor>, music_rate: f32) {
    let [banner_zoom, banner_cx, banner_cy] = banner_layout();
    if (music_rate - 1.0).abs() > 0.001 {
        let text = cached_music_rate_banner_text(music_rate);
        actors.push(act!(quad: align(0.5, 0.5): xy(banner_cx, 75.0f32.mul_add(banner_zoom, banner_cy)): setsize(BANNER_NATIVE_WIDTH * banner_zoom, 14.0 * banner_zoom): z(52): diffuse(0.117, 0.156, 0.184, 0.8)));
        actors.push(act!(text: font("miso"): settext(text): align(0.5, 0.5): xy(banner_cx, 75.0f32.mul_add(banner_zoom, banner_cy)): zoom(0.85 * banner_zoom): shadowlength(1.0): z(53): diffuse(1.0, 1.0, 1.0, 1.0)));
    }
}

pub(in crate::screens::select_music) fn push_folder_stats(
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    [immediate_chart_p1, immediate_chart_p2]: [Option<&ChartData>; 2],
) {
    let play_style = state.session.play_style;
    let solo_side = solo_runtime_side(play_style, state.session.player_side);
    let is_versus = play_style.is_versus();
    let target_chart_type = play_style.chart_type();
    if is_versus {
        push_folder_stats_overlay(
            actors,
            state,
            asset_manager,
            profile_data::PlayerSide::P1,
            state.profiles.display_name(profile_data::PlayerSide::P1),
            target_chart_type,
            immediate_chart_p1,
            state.preferred_difficulty_index,
            true,
        );
        push_folder_stats_overlay(
            actors,
            state,
            asset_manager,
            profile_data::PlayerSide::P2,
            state.profiles.display_name(profile_data::PlayerSide::P2),
            target_chart_type,
            immediate_chart_p2,
            state.p2_preferred_difficulty_index,
            true,
        );
    } else {
        push_folder_stats_overlay(
            actors,
            state,
            asset_manager,
            solo_side,
            state.profiles.display_name(solo_side),
            target_chart_type,
            immediate_chart_p1,
            state.preferred_difficulty_index,
            false,
        );
    }
}

/// Places a preview marker built on an earlier frame.
pub(in crate::screens::select_music) fn move_preview_marker(actor: &mut Actor, marker: Option<PreviewMarker>, graph_left: f32) {
    if let (Some(marker), Actor::Sprite { offset, size, .. }) = (marker, actor) {
        offset[0] = marker.x + graph_left;
        size[0] = SizeSpec::Px(marker.width);
    }
}

pub(in crate::screens::select_music) fn push_chart_panels_panel(
    panel: &mut Panel<ChartPanelsInput, ChartPanelsHold, usize>,
    actors: &mut Vec<Actor>,
    state: &State,
    asset_manager: &dyn AssetView,
    screen: PanelScreen,
    selection: PanelSelection,
    charts: [Option<&ChartData>; 2],
) {
    let allow_gs_fetch = allow_gs_fetch_for_selection(state);
    let displayed = [
        state.displayed_chart_p1.as_ref(),
        state.displayed_chart_p2.as_ref(),
    ];
    let graphs = [&state.current_graph_mesh, &state.current_graph_mesh_p2];
    let preview_sec = if state.policy.media.show_preview_marker {
        preview_song_sec(state)
    } else {
        None
    };
    let markers = displayed.map(|chart| preview_marker(chart, preview_sec, chart_panel_width()));
    let solo_side = solo_runtime_side(state.session.play_style, state.session.player_side);
    let expanded = step_artist_expanded(state);
    let cycle_elapsed = state.session_elapsed - state.step_artist_cycle_base;
    let step_artist_cycle_slot = |chart: Option<&ChartData>| -> Option<usize> {
        let (_, count) = step_artist_values(chart?);
        (count > 1).then(|| step_artist_cycle(cycle_elapsed) % count)
    };
    let step_artist_cycle = if expanded {
        [None, None]
    } else if state.session.play_style.is_versus() {
        [
            step_artist_cycle_slot(charts[0]),
            step_artist_cycle_slot(charts[1]),
        ]
    } else {
        [step_artist_cycle_slot(charts[0]), None]
    };
    let input = ChartPanelsInput {
        screen,
        selection,
        session: state.session,
        presentation: state.policy.presentation,
        active_color_index: state.active_color_index,
        machine_font: state.policy.machine_font,
        random_bpm_cycle: charts[0]
            .is_some_and(|chart| matches!(chart.display_bpm, Some(ChartDisplayBpm::Random)))
            .then(|| random_bpm_cycle(state.session_elapsed)),
        step_artist_cycle,
        displayed_charts: displayed
            .map(|chart| chart.map(|chart| (address(&*chart.song), chart.chart_ix))),
        graphs: graphs.map(|graph| graph.as_deref().map_or(0, address)),
        markers: markers.map(|marker| marker.is_some()),
        pattern_info: state.pattern_info.visible,
        allow_gs_fetch,
        scores: std::array::from_fn(|side_index| {
            let runtime = &state.scoreboxes[side_index];
            let chart = if state.session.play_style.is_versus() {
                charts[side_index]
            } else if side_index == profile_data::player_side_index(solo_side) {
                charts[0]
            } else {
                None
            };
            PaneScoresInput {
                presentation: state.scorebox_presentation[side_index].revision(),
                online_active: runtime.online_active,
                show_ex_score: runtime.show_ex_score,
                chart_matches: runtime.chart_hash.as_deref()
                    == chart.map(|chart| chart.short_hash.as_str()),
                within_loading_grace: state.scorebox_fetch_phase[side_index]
                    .within_loading_grace(state.selection_animation_timer),
            }
        }),
    };
    let graph_left = chart_graph_left();
    panel.push(
        actors,
        input,
        || {
            (
                focused_song(state).cloned(),
                displayed.map(Option::<&DisplayedChart>::cloned),
                graphs.map(Clone::clone),
            )
        },
        |actors, moving| {
            push_chart_panels(actors, moving, state, asset_manager, charts, markers);
        },
        |&side, actor| move_preview_marker(actor, markers[side], graph_left),
    );
}


pub(in crate::screens::select_music) fn push_steps_panel(
    panel: &mut Panel<StepsPanelInput, StepsPanelHold, music_wheel::Pulse>,
    actors: &mut Vec<Actor>,
    state: &State,
    screen: PanelScreen,
    selection: PanelSelection,
    clock: &music_wheel::PulseClock,
) {
    let input = StepsPanelInput {
        screen,
        selection,
        play_style: state.session.play_style,
        difficulty_color_scheme: state.policy.presentation.difficulty_color_scheme,
        active_color_index: state.active_color_index,
        machine_font: state.policy.machine_font,
        chart_cache: (
            state.cached_song.as_deref().map_or(0, address),
            state.cached_chart_type,
            state
                .cached_edits
                .as_ref()
                .map_or(0, |edits| edits.indices.len()),
        ),
        selected_steps: [state.selected_steps_index, state.p2_selected_steps_index],
        selected_is_favorite: music_wheel::selected_slot_is_favorite(&state.music_wheel),
    };
    panel.push(
        actors,
        input,
        || [focused_song(state).cloned(), state.cached_song.clone()],
        |actors, moving| {
            push_steps_display_and_highlight(actors, moving, state, clock);
        },
        |pulse, actor| pulse.update(clock, actor),
    );
}

fn push_steps_display_and_highlight(
    actors: &mut Vec<Actor>,
    moving: &mut Moving<music_wheel::Pulse>,
    state: &State,
    clock: &music_wheel::PulseClock,
) {
    let presentation = state.policy.presentation;
    // Steps Display List
    let [lst_cx, lst_cy] = steps_list_center();
    actors.push(act!(quad: align(0.5, 0.5): xy(lst_cx, lst_cy): setsize(32.0, 152.0): z(120): diffuse(UI_BOX_BG_COLOR[0], UI_BOX_BG_COLOR[1], UI_BOX_BG_COLOR[2], UI_BOX_BG_COLOR[3])));

    let (difficulty_rows, _) = selected_difficulty_rows(state);
    for (slot, row) in difficulty_rows.into_iter().enumerate() {
        let y = (slot as i32 - 2) as f32 * 30.0;
        actors.push(act!(quad: align(0.5, 0.5): xy(lst_cx, lst_cy + y): setsize(28.0, 28.0): z(121): diffuse(0.059, 0.059, 0.059, 1.0)));
        if let Some(chart) = row.chart {
            let c = color::difficulty_rgba_with_scheme(
                &chart.difficulty,
                state.active_color_index,
                presentation.difficulty_color_scheme,
            );
            actors.push(act!(text: font(machine_font_key(state.policy.machine_font, FontRole::Header)): settext(cached_u32_text(chart.meter)): align(0.5, 0.5): xy(lst_cx, lst_cy + y): zoom(0.45): z(122): diffuse(c[0], c[1], c[2], 1.0)));
        }
    }

    music_wheel::push_selection_highlight(actors, &state.music_wheel, clock, moving);
}

pub(in crate::screens::select_music) fn push_wheel_slots_panel(
    panel: &mut Panel<WheelSlotsInput, WheelSlotsHold, music_wheel::Pulse>,
    actors: &mut Vec<Actor>,
    state: &State,
    screen: PanelScreen,
    selection: PanelSelection,
    selection_animation_beat: f32,
    clock: &music_wheel::PulseClock,
) {
    let expanded = [&state.expanded_series_name, &state.expanded_pack_name];
    let song_select_bg_mode = state.policy.media.song_select_bg_mode;
    let visible_slots = music_wheel::visible_slots_mask(state.wheel_offset_from_selection);
    let dy = state.wheel_offset_from_selection * music_wheel::slot_spacing();
    let input = WheelSlotsInput {
        screen,
        selection,
        presentation: state.policy.presentation,
        policy: state.policy.wheel,
        song_select_bg_mode,
        bg_registry_generation: (song_select_bg_mode
            != deadsync_config::theme::SelectMusicSongSelectBgMode::Off)
            .then(deadlib_assets::texture_registry_generation),
        machine_font: state.policy.machine_font,
        visible_slots,
        sort_mode: state.sort_mode,
        runtime_revision: state.music_wheel_revision,
        item_bg_revision: state.wheel_item_bg_revision,
        expanded: expanded.map(|name| name.as_deref().map_or(0, address)),
        // Names only ever leave this set while the screen is open.
        new_packs: state.new_pack_names.len(),
    };
    panel.push_offset(
        actors,
        input,
        [0.0, dy],
        || (focused_song(state).cloned(), expanded.map(Clone::clone)),
        |actors, moving| {
            push_wheel_slots(
                actors,
                moving,
                state,
                visible_slots,
                selection_animation_beat,
                clock,
            );
        },
        |pulse, actor| pulse.update(clock, actor),
    );
}

fn push_wheel_slots(
    actors: &mut Vec<Actor>,
    moving: &mut Moving<music_wheel::Pulse>,
    state: &State,
    visible_slots: u32,
    selection_animation_beat: f32,
    clock: &music_wheel::PulseClock,
) {
    let presentation = state.policy.presentation;
    music_wheel::push_moving_slots(
        actors,
        &music_wheel::MusicWheelParams {
            machine_font: state.policy.machine_font,
            entries: &state.entries,
            selected_index: state.selected_index,
            position_offset_from_selection: 0.0,
            selection_animation_timer: state.selection_animation_timer,
            selection_animation_beat,
            color_pack_headers: matches!(
                state.sort_mode,
                WheelSortMode::Series | WheelSortMode::Group
            ),
            pack_color_indices: Some(&state.pack_color_indices),
            song_box_color: None,
            song_text_color: None,
            song_text_color_overrides: None,
            show_pack_sync: presentation.pack_ini_offsets,
            show_golf_pars: presentation.show_golf_pars,
            show_music_wheel_grades: state.policy.wheel.show_grades,
            show_music_wheel_lamps: state.policy.wheel.show_lamps,
            itl_rank_mode: state.policy.wheel.itl_rank_mode,
            show_itl_points: state.policy.wheel.show_itl_points,
            song_select_bg_mode: state.policy.media.song_select_bg_mode,
            song_select_bg_paths: &state.last_requested_wheel_item_bg_paths,
            song_select_bg_texture_keys: &state.wheel_item_bg_texture_keys,
            expanded_series_name: state.expanded_series_name.as_deref(),
            expanded_pack_name: state.expanded_pack_name.as_deref(),
            new_pack_names: matches!(
                state.sort_mode,
                WheelSortMode::Series | WheelSortMode::Group
            )
            .then_some(&state.new_pack_names),
            default_sync_offset: presentation.default_sync_offset,
            runtime: &state.music_wheel,
        },
        visible_slots,
        clock,
        moving,
    );
}

