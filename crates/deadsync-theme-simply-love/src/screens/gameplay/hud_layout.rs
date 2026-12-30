use super::*;

pub(super) fn banner_visibility(
    play_style: profile_data::PlayStyle,
    num_cols: usize,
    wide: bool,
    ultrawide: bool,
    first_mask: profile_data::StepStatisticsMask,
    second_mask: profile_data::StepStatisticsMask,
) -> (bool, bool) {
    if play_style.is_single() && num_cols <= play_style.cols_per_player() {
        (
            first_mask.contains(profile_data::StepStatisticsMask::SONG_BANNER),
            wide && first_mask.pack_info_enabled(),
        )
    } else if play_style.is_double() && wide && !ultrawide {
        (
            first_mask.contains(profile_data::StepStatisticsMask::SONG_BANNER),
            first_mask.pack_info_enabled(),
        )
    } else if play_style.is_versus() && wide && !ultrawide {
        (
            (first_mask | second_mask).contains(profile_data::StepStatisticsMask::SONG_BANNER),
            false,
        )
    } else {
        (false, false)
    }
}

/// Video banner sources that the current Gameplay Step Statistics layout will draw.
pub fn visible_banner_paths(state: &impl GameplayScreenView) -> [Option<&Path>; 2] {
    visible_banner_paths_for(state, state.presentation())
}

pub(super) fn visible_banner_paths_for<'a>(
    state: &'a ActiveGameplayStage,
    presentation: &'a GameplayPresentation,
) -> [Option<&'a Path>; 2] {
    let first_mask = state
        .profiles()
        .first()
        .map_or(profile_data::StepStatisticsMask::empty(), |p| {
            p.step_statistics
        });
    let second_mask = state
        .profiles()
        .get(1)
        .map_or(profile_data::StepStatisticsMask::empty(), |p| {
            p.step_statistics
        });
    let (song_visible, pack_visible) = banner_visibility(
        presentation.runtime_view.play_style,
        state.num_cols(),
        is_wide(),
        screen_width() / screen_height().max(1.0) > (21.0 / 9.0),
        first_mask,
        second_mask,
    );

    [
        if song_visible {
            state.song().banner_path.as_deref()
        } else {
            None
        },
        if pack_visible {
            presentation.pack_banner_path.as_deref()
        } else {
            None
        },
    ]
}

/// Compatibility entry point for callers prewarming noteskin components.
pub fn notefield_model_cache_from_assets(
    assets: &GameplayNoteskinAssets,
    num_players: usize,
) -> [RefCell<ModelMeshCache>; MAX_PLAYERS] {
    std::array::from_fn(|player| {
        RefCell::new(if player < num_players {
            ModelMeshCache::for_noteskins(assets.components_for_player(player))
        } else {
            ModelMeshCache::default()
        })
    })
}

/// Compatibility constructor for callers that initialize and present a stage together.
pub fn init(
    song: Arc<SongData>,
    charts: [Arc<ChartData>; MAX_PLAYERS],
    gameplay_charts: [Arc<GameplayChartData>; MAX_PLAYERS],
    viewport: GameplayViewport,
    session: GameplaySession,
    config: GameplayConfig,
    active_color_index: i32,
    music_rate: f32,
    scroll_speed: [ScrollSpeedSetting; MAX_PLAYERS],
    player_profiles: [profile_data::Profile; MAX_PLAYERS],
    replay_edges: Option<Vec<ReplayInputEdge>>,
    replay_offsets: Option<ReplayOffsetSnapshot>,
    replay_status_text: Option<Arc<str>>,
    stage_intro_text: Arc<str>,
    lead_in_timing: Option<LeadInTiming>,
    course_display_carry: Option<[CourseDisplayCarry; MAX_PLAYERS]>,
    course_display_totals: Option<[CourseDisplayTotals; MAX_PLAYERS]>,
    course_display_timing: Option<CourseDisplayTiming>,
    course_modifiers: Option<Arc<str>>,
    course_life_config: [CourseLifeConfig; MAX_PLAYERS],
    include_post_fail_passes: bool,
    course_display_info: Option<CourseDisplayInfo>,
    course_banner_path: Option<PathBuf>,
    combo_carry: [u32; MAX_PLAYERS],
    song_lua_data: PreparedGameplaySongLua,
    init_view: GameplayInitView,
) -> State {
    let (prepared, scene) = prepare_gameplay_stage(GameplayStageInput {
        song,
        charts,
        gameplay_charts,
        viewport,
        session,
        config,
        active_color_index,
        music_rate,
        scroll_speed,
        player_profiles,
        replay_edges,
        replay_offsets,
        lead_in_timing,
        course_display_carry,
        course_display_totals,
        course_display_timing,
        course_modifiers,
        course_life_config,
        include_post_fail_passes,
        combo_carry,
        song_lua_data,
        mini_indicator: Default::default(),
    });
    let mut state = present_stage(
        prepared,
        stage_intro_text,
        replay_status_text,
        course_display_info,
        course_banner_path,
        init_view,
    );
    let (gameplay, session, warm_dynamic_scene) = state.song_lua_attachment_parts();
    attach_prepared_song_lua(gameplay, session, scene, warm_dynamic_scene);
    state
}

#[derive(Debug)]
pub(super) struct GameplayLobbyHudVisibility {
    pub(super) visible: bool,
}

impl Default for GameplayLobbyHudVisibility {
    fn default() -> Self {
        Self { visible: true }
    }
}

impl GameplayLobbyHudVisibility {
    pub(super) const fn toggle(&mut self) {
        self.visible = !self.visible;
    }

    #[inline(always)]
    pub(super) const fn should_render(&self, joined_lobby: bool, waiting: bool) -> bool {
        joined_lobby && (waiting || self.visible)
    }
}

pub(super) fn intro_text_width_for_font(asset_manager: &dyn AssetView, font_key: &str, text: &str) -> f32 {
    asset_manager.with_fonts(|all_fonts| {
        asset_manager
            .with_font(font_key, |f| {
                font::measure_line_width_logical(f, text, all_fonts) as f32
            })
            .unwrap_or(0.0)
            .max(0.0)
    })
}

pub(super) fn intro_text_width(asset_manager: &dyn AssetView, state: &impl GameplayScreenView, text: &str) -> f32 {
    intro_text_width_for_font(
        asset_manager,
        machine_font_key(state.presentation().machine_font(), FontRole::Header),
        text,
    )
}

#[inline]
pub(super) fn cached_intro_text_width(cache: &Cell<Option<f32>>, measure: impl FnOnce() -> f32) -> f32 {
    if let Some(width) = cache.get() {
        return width;
    }
    let width = measure();
    cache.set(Some(width));
    width
}

pub(super) fn intro_text_target_x(
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    text: &str,
    play_style: profile_data::PlayStyle,
    player_side: profile_data::PlayerSide,
    center_1player_notefield: bool,
) -> f32 {
    let centered_notefield = state.num_players() == 1
        && (play_style.is_double() || (play_style.is_single() && center_1player_notefield));
    if !centered_notefield || state.cols_per_player() == 0 {
        return screen_center_x();
    }

    // Simply Love ScreenGameplay in/default.lua: when one human player's
    // notefield is centered, move the Stage/Event text outside GetNotefieldWidth().
    let side_sign = match player_side {
        profile_data::PlayerSide::P1 => -1.0,
        profile_data::PlayerSide::P2 => 1.0,
    };
    let notefield_width = state.cols_per_player() as f32 * 64.0;
    let text_width = cached_intro_text_width(&state.presentation().intro_text_width, || {
        intro_text_width(asset_manager, state, text)
    });
    text_width
        .mul_add(INTRO_TEXT_GETWIDTH_PAD, notefield_width * 0.5)
        .mul_add(side_sign, screen_center_x())
}

pub(super) fn push_stage_label(
    actors: &mut Vec<Actor>,
    state: &impl GameplayScreenView,
    asset_manager: &dyn AssetView,
    motion: GameplayHudMotion,
) {
    let presentation = state.presentation();
    let intro_text = presentation.stage_intro_text.as_ref();
    if intro_text.is_empty() {
        return;
    }
    if let Some(hud) = &presentation.hud {
        (hud.stage_badge)(
            actors,
            GameplayStageBadgeView {
                text: &presentation.stage_intro_text,
                round: presentation.stage_round,
                motion,
            },
        );
        return;
    }
    if !intro_text.starts_with("RESTART ")
        && state.total_elapsed_in_screen() < INTRO_TEXT_SETTLE_SECONDS
    {
        return;
    }
    let text_x = intro_text_target_x(
        state,
        asset_manager,
        intro_text,
        state.presentation().hud_snapshot.play_style,
        state.presentation().hud_snapshot.player_side,
        state.presentation().runtime_view.policy.center_single_notefield,
    );
    actors.push(act!(text:
        font(machine_font_key(state.presentation().machine_font(), FontRole::Header)): settext(state.presentation().stage_intro_text.clone()):
        align(0.5, 0.5): xy(text_x, screen_height() - 30.0):
        zoom(0.4):
        shadowlength(1.0):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(TOP_SCREEN_HUD_Z)
    ));
}

pub(super) fn system_footer_player(
    player: &profile_data::GameplayHudPlayerSnapshot,
) -> Option<(&str, Option<AvatarParams<'_>>)> {
    player.joined.then(|| {
        let text = if player.guest || player.hide_username {
            ""
        } else {
            player.display_name.as_str()
        };
        let avatar = if player.guest {
            None
        } else {
            player
                .avatar_texture_key
                .as_deref()
                .map(|texture_key| AvatarParams { texture_key })
        };
        (text, avatar)
    })
}

pub(super) fn push_system_profile_footer(
    actors: &mut Vec<Actor>,
    state: &impl GameplayScreenView,
    visual_policy: crate::views::SimplyLoveVisualPolicyView,
    presentation_skeleton: &mut GameplayPresentationSkeleton,
) {
    let hud = &state.presentation().hud_snapshot;
    let p1_footer = system_footer_player(&hud.p1);
    let p2_footer = system_footer_player(&hud.p2);
    let (left_text, right_text, left_avatar, right_avatar) = if hud.play_style.is_versus() {
        (
            p1_footer.map(|footer| footer.0),
            p2_footer.map(|footer| footer.0),
            p1_footer.and_then(|footer| footer.1),
            p2_footer.and_then(|footer| footer.1),
        )
    } else {
        match hud.player_side {
            profile_data::PlayerSide::P1 => (
                p1_footer.map(|footer| footer.0),
                None,
                p1_footer.and_then(|footer| footer.1),
                None,
            ),
            profile_data::PlayerSide::P2 => (
                None,
                p2_footer.map(|footer| footer.0),
                None,
                p2_footer.and_then(|footer| footer.1),
            ),
        }
    };
    presentation_skeleton.push(STATIC_FOOTER, actors, |actors| {
        if let Some(draw) = state.presentation().hud.as_ref().and_then(|hud| hud.profile_footer) {
            draw(actors, deadsync_theme::views::GameplayProfileFooterView {
                player_names: [left_text, right_text],
            });
            return;
        }
        let mut footer = screen_bar::build_no_background(ScreenBarParams {
            visual_policy,
            title: "",
            title_placement: screen_bar::ScreenBarTitlePlacement::Center,
            position: screen_bar::ScreenBarPosition::Bottom,
            transparent: true,
            fg_color: [1.0; 4],
            left_text,
            center_text: None,
            right_text,
            left_avatar,
            right_avatar,
        });
        // ScreenBar's text is at local z=2. Keep the composed text on the
        // protected TopScreen layer, above song-local foreground/AFT sprites.
        match &mut footer {
            Actor::Frame { z, .. } | Actor::SharedFrame { z, .. } => {
                *z = TOP_SCREEN_HUD_Z - 2;
            }
            _ => unreachable!("screen bar builders always return frames"),
        }
        actors.push(footer);
    });
}

#[derive(Clone, Copy)]
pub(super) struct StepStatsScorePos {
    pub(super) score_x: f32,
    pub(super) score_y: f32,
    pub(super) hard_ex_x: f32,
    pub(super) hard_ex_y: f32,
}

pub(super) fn step_stats_score_pos(
    player_side: profile_data::PlayerSide,
    score_x_other: f32,
    note_field_is_centered: bool,
) -> StepStatsScorePos {
    match (player_side, note_field_is_centered) {
        (profile_data::PlayerSide::P1, true) => StepStatsScorePos {
            score_x: score_x_other + widescale(-75.0, -124.0),
            score_y: widescale(150.0, 92.0),
            hard_ex_x: score_x_other + widescale(-74.0, -123.0),
            hard_ex_y: widescale(146.0, 90.0),
        },
        (profile_data::PlayerSide::P1, false) => StepStatsScorePos {
            score_x: score_x_other + widescale(-167.0, -244.0),
            score_y: 75.0,
            hard_ex_x: score_x_other + widescale(-166.0, -243.0),
            hard_ex_y: 73.0,
        },
        (profile_data::PlayerSide::P2, true) => StepStatsScorePos {
            score_x: score_x_other + widescale(32.0, 65.0),
            score_y: widescale(150.0, 92.0),
            hard_ex_x: score_x_other + widescale(-20.0, 12.0),
            hard_ex_y: widescale(146.0, 90.0),
        },
        (profile_data::PlayerSide::P2, false) => StepStatsScorePos {
            score_x: score_x_other + widescale(141.0, 189.0),
            score_y: 75.0,
            hard_ex_x: score_x_other + widescale(88.0, 135.0),
            hard_ex_y: 73.0,
        },
    }
}

pub(super) fn gameplay_bpm_x(
    position: deadsync_config::theme::GameplayBpmPosition,
    num_players: usize,
    play_style: profile_data::PlayStyle,
    player_side: profile_data::PlayerSide,
    playfield_center_x: f32,
    field_width: f32,
    nps_graph_at_top: bool,
) -> f32 {
    if position == deadsync_config::theme::GameplayBpmPosition::NearField
        && num_players == 1
        && play_style.is_single()
    {
        let side = if player_side == profile_data::PlayerSide::P1 {
            1.0
        } else {
            -1.0
        };
        return playfield_center_x + side * field_width.mul_add(0.5, 20.0);
    }

    let note_field_is_centered = (playfield_center_x - screen_center_x()).abs() < 1.0;
    if num_players == 1 && note_field_is_centered && nps_graph_at_top {
        let side_shift = if player_side == profile_data::PlayerSide::P1 {
            0.3
        } else {
            -0.3
        };
        return screen_width().mul_add(side_shift, screen_center_x());
    }

    screen_center_x()
}

pub(super) fn offset_gameplay_hud_x(
    base_x: f32,
    player_side: profile_data::PlayerSide,
    note_field_offset_x: i32,
) -> f32 {
    let side_sign = if player_side == profile_data::PlayerSide::P1 {
        -1.0
    } else {
        1.0
    };
    base_x + side_sign * note_field_offset_x.clamp(0, 50) as f32
}

pub(super) fn upper_nps_graph_x(
    player_side: profile_data::PlayerSide,
    notefield_x: f32,
    graph_w: f32,
    note_field_offset_x: i32,
) -> f32 {
    let base_x = if (notefield_x - screen_center_x()).abs() < 1.0 {
        graph_w.mul_add(-0.5, screen_center_x())
    } else if player_side == profile_data::PlayerSide::P1 {
        screen_center_x() - graph_w - widescale(45.0, 95.0)
    } else {
        screen_center_x() + widescale(45.0, 95.0)
    };
    offset_gameplay_hud_x(base_x, player_side, note_field_offset_x)
}

#[inline(always)]
pub(super) fn ranges_overlap(a_center: f32, a_size: f32, b_center: f32, b_size: f32) -> bool {
    let a_half = a_size * 0.5;
    let b_half = b_size * 0.5;
    a_center - a_half < b_center + b_half && b_center - b_half < a_center + a_half
}

pub(super) fn saved_targets_hit_meter(profile: &profile_data::Profile, num_cols: usize, meter_y: f32) -> bool {
    if num_cols == 0 || !meter_y.is_finite() {
        return false;
    }

    let offset_y = profile.note_field_offset_y.clamp(-50, 50) as f32;
    let receptor_y_normal = screen_center_y() + RECEPTOR_Y_OFFSET_FROM_CENTER + offset_y;
    let receptor_y_reverse = screen_center_y() + RECEPTOR_Y_OFFSET_FROM_CENTER_REVERSE + offset_y;
    let receptor_y_centered = f32::midpoint(receptor_y_normal, receptor_y_reverse);
    // This HUD dodge follows the player's chosen layout only. Live song
    // Lua/attack effects may move receptors, but should not move the rating box.
    let scroll = scroll_effects_from_option(profile.scroll_option);

    (0..num_cols).any(|col| {
        let receptor_y = scroll_receptor_y(
            scroll.reverse_percent_for_column(col, num_cols),
            scroll.centered,
            receptor_y_normal,
            receptor_y_reverse,
            receptor_y_centered,
        );
        ranges_overlap(
            receptor_y,
            TARGET_ARROW_PIXEL_SIZE,
            meter_y,
            DIFFICULTY_METER_SIZE,
        )
    })
}

pub(super) fn difficulty_meter_hits_targets(
    state: &impl GameplayScreenView,
    profile: &profile_data::Profile,
    player_idx: usize,
    field_x: f32,
    field_w: f32,
    meter_x: f32,
    meter_y: f32,
) -> bool {
    if player_idx >= state.num_players()
        || !field_x.is_finite()
        || !field_w.is_finite()
        || !meter_x.is_finite()
        || !meter_y.is_finite()
        || field_w <= 0.0
    {
        return false;
    }
    if !ranges_overlap(field_x, field_w, meter_x, DIFFICULTY_METER_SIZE) {
        return false;
    }

    let col_start = player_idx.saturating_mul(state.cols_per_player());
    let num_cols = (col_start + state.cols_per_player())
        .min(state.num_cols())
        .saturating_sub(col_start);
    if num_cols == 0 {
        return false;
    }

    saved_targets_hit_meter(profile, num_cols, meter_y)
}

#[inline(always)]
pub(super) fn side_difficulty_meter_x(player_side: profile_data::PlayerSide) -> f32 {
    match player_side {
        profile_data::PlayerSide::P1 => DIFFICULTY_METER_SIZE * 0.5,
        profile_data::PlayerSide::P2 => DIFFICULTY_METER_SIZE.mul_add(-0.5, screen_width()),
    }
}

pub(super) fn difficulty_meter_x(
    state: &impl GameplayScreenView,
    profile: &profile_data::Profile,
    player_idx: usize,
    player_side: profile_data::PlayerSide,
    field_x: f32,
    field_w: f32,
    normal_x: f32,
) -> f32 {
    let resting_x = offset_gameplay_hud_x(normal_x, player_side, profile.note_field_offset_x);
    if difficulty_meter_hits_targets(
        state,
        profile,
        player_idx,
        field_x,
        field_w,
        resting_x,
        DIFFICULTY_METER_Y,
    ) {
        side_difficulty_meter_x(player_side)
    } else {
        resting_x
    }
}

pub(super) fn write_gameplay_lobby_wait_text(
    joined: &lobby_data::JoinedLobby,
    local_players_ready: bool,
    reconnect_status_text: Option<&str>,
    text: &mut String,
) -> bool {
    text.clear();
    if let Some(reconnect) = reconnect_status_text {
        text.push_str(reconnect);
        return true;
    }

    let key = match lobby_data::gameplay_lobby_wait_status(joined, "ScreenGameplay") {
        lobby_data::GameplayLobbyWaitStatus::Ready => return false,
        lobby_data::GameplayLobbyWaitStatus::WaitingForReadyUp => "WaitingForReadyUp",
        lobby_data::GameplayLobbyWaitStatus::WaitingForSync => "WaitingForSync",
    };
    text.push_str(&tr("Lobby", key));
    if !local_players_ready {
        text.push('\n');
        text.push_str(&tr("Gameplay", "PressStartToReadyUp"));
    }
    true
}

pub(super) fn gameplay_lobby_wait_active(state: &impl GameplayScreenView) -> bool {
    state.lobby().waiting()
}

pub(super) fn write_gameplay_lobby_hud_status(state: &impl GameplayScreenView, text: &mut String) -> bool {
    text.clear();
    if !gameplay_lobby_wait_active(state) {
        return false;
    }
    let lobby = state.lobby().runtime_view();
    let joined = lobby
        .snapshot
        .joined_lobby
        .as_ref()
        .expect("active lobby wait has a joined lobby");
    if !write_gameplay_lobby_wait_text(
        joined,
        state.lobby().local_players_ready(),
        lobby.reconnect_status_text.as_deref(),
        text,
    ) {
        return false;
    }
    text.push('\n');
    if let Some(elapsed) = state.lobby().disconnect_hold_elapsed() {
        let remaining = (lobby.disconnect_hold_seconds - elapsed)
            .ceil()
            .max(0.0) as i32;
        let mut remaining_text = InlineText::new();
        let inserted = remaining_text.push_i32(remaining);
        debug_assert!(inserted, "every i32 fits in InlineText");
        tr_fmt_into(
            text,
            "Lobby",
            "DisconnectHoldingFormat",
            &[
                ("remaining", remaining_text.as_str()),
                ("s", if remaining == 1 { "" } else { "s" }),
            ],
        );
    } else {
        text.push_str(&tr("Lobby", "DisconnectBasicPrompt"));
    }
    true
}

