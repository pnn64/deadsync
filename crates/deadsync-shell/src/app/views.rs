use super::*;

// Gameplay preparation loads Lua and builds the stage on the worker stack.
// Debug builds need room for the stage's large temporaries as well as Lua calls.
pub(super) const GAMEPLAY_PREPARE_STACK_BYTES: usize = 32 * 1024 * 1024;

pub(super) struct PendingGameplayInit {
    pub(super) receiver: std::sync::mpsc::Receiver<Result<GameplayState, String>>,
    pub(super) finish: PendingGameplayFinish,
    pub(super) loading: Option<SongLuaLoading>,
    pub(super) stage_card: Option<StageCardVisit>,
    pub(super) ready: Option<Box<GameplayState>>,
}

impl PendingGameplayInit {
    pub(super) fn poll(&mut self, now: Instant) -> Result<Option<GameplayState>, String> {
        if self.ready.is_some() {
            return if self.stage_card.as_ref().is_some_and(|card| !card.finished(now)) {
                Ok(None)
            } else {
                Ok(self.ready.take().map(|state| *state))
            };
        }
        let stage = match self.receiver.try_recv() {
            Ok(result) => result?,
            Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(None),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                return Err("Gameplay preparation worker stopped without returning a state".into());
            }
        };
        if let Some(card) = &mut self.stage_card {
            card.mark_ready(now);
            if !card.finished(now) {
                self.ready = Some(Box::new(stage));
                return Ok(None);
            }
        }
        Ok(Some(stage))
    }
}

pub(super) enum PendingGameplayFinish {
    Gameplay(GameplayInitFinish),
    Practice(PracticeInitFinish),
}

pub(super) struct PracticeInitFinish {
    pub(super) started: Instant,
    pub(super) payload_ms: f64,
    pub(super) config: config::app_config::Config,
    pub(super) init: crate::gameplay_runtime::PracticeInit,
    pub(super) edit_snapshot: Option<PracticeEditSnapshot>,
}

pub(super) struct GameplayPreload {
    pub(super) song_path: PathBuf,
    pub(super) requested_chart_ixs: Vec<usize>,
    pub(super) gameplay_song: Vec<GameplayChartData>,
    pub(super) song_lua: crate::gameplay_entry::PreparedGameplaySongLua,
    pub(super) song_lua_mode: config::options::SongLuaMode,
    pub(super) payload_ms: f64,
    pub(super) elapsed_ms: f64,
}

pub(super) struct PendingGameplayPreload {
    pub(super) receiver: std::sync::mpsc::Receiver<Result<GameplayPreload, String>>,
    pub(super) ready: Option<Result<GameplayPreload, String>>,
    pub(super) enter_requested: bool,
    pub(super) loading: Option<SongLuaLoading>,
}

#[inline(always)]
pub(super) const fn holds_select_music_frame(
    screen: CurrentScreen,
    enter_requested: bool,
    preload_ready: bool,
) -> bool {
    matches!(screen, CurrentScreen::SelectMusic) && enter_requested && !preload_ready
}

pub(super) struct GameplayInitFinish {
    pub(super) started: Instant,
    pub(super) entry_started: Instant,
    pub(super) payload_ms: f64,
    pub(super) restart: bool,
    pub(super) lua_reload: bool,
    pub(super) reused_payload: bool,
    pub(super) config: config::app_config::Config,
}

pub(super) fn evaluation_context_view(
    profile: &profile_data::MusicProfileSnapshot,
    judgment_preset: JudgmentPalettePreset,
) -> EvaluationHostContext {
    let profiles = &profile.scorebox;
    let judgment_palettes = deadsync_config::judgment_palettes::runtime_catalog(judgment_preset);
    EvaluationHostContext {
        play_style: profiles.play_style,
        player_side: profiles.player_side,
        players: std::array::from_fn(|player_idx| {
            let player = &profiles.sides[player_idx];
            let side = if profiles.play_style.player_count() >= 2 {
                profile_data::player_side_for_index(player_idx)
            } else {
                profiles.player_side
            };
            let runtime_profile = profile_data::compat::get_for_side(side);
            EvaluationPlayerView {
                joined: player.joined,
                guest: player.guest,
                avatar_texture_key: profile.avatar_texture_keys[player_idx]
                    .as_ref()
                    .map(ToString::to_string),
                display_name: player.display_name.to_string(),
                groovestats_linked: !player.leaderboard.api_key().trim().is_empty(),
                arrowcloud_linked: !player.leaderboard.arrowcloud_api_key().trim().is_empty(),
                judgment_palette: judgment_palettes
                    .resolve(runtime_profile.judgment_palette_id.as_deref()),
            }
        }),
    }
}

pub(super) fn build_course_summary_eval_state(
    evaluation_mount: EvaluationMount,
    stage: &stage_stats::StageSummary,
    routine_shared: Option<&stage_stats::PlayerStageSummary>,
    course_graph_stages: &[Vec<deadsync_theme::views::CourseGraphStageView>; MAX_PLAYERS],
    active_color_index: i32,
    config: &config::app_config::Config,
    mounted_overview: bool,
    judgment_preset: JudgmentPalettePreset,
) -> CourseEvaluationPage {
    let profile = profile_data::runtime_music_profile_snapshot(
        config.enable_groovestats,
        config.enable_arrowcloud,
        config.auto_populate_gs_scores,
    );
    let profiles = course_summary_profiles(stage, profile.scorebox.play_style, profile.scorebox.player_side);
    let evaluation_stage = EvaluationStage::from_stage_result(
        stage,
        profiles.each_ref().map(|profile| {
            profile.as_ref().map(|(side, profile)| (*side, profile.scroll_speed))
        }),
    );
    let scores = build_course_summary_score_info(
        stage,
        routine_shared,
        course_graph_stages,
        profile.scorebox.play_style,
        &profiles,
    ).into();
    let routine_percent = routine_shared.map(|shared| shared.score_percent);
    let overview = evaluation_views::prepare_overview(
        mounted_overview, &scores, routine_percent, None, profile.scorebox.play_style,
        profile.scorebox.player_side,
    );
    let capture = EvaluationCapture::from_scores(&scores);
    let state = (evaluation_mount.init_course)(
        scores,
        routine_percent,
        stage.duration_seconds,
        evaluation_context_view(&profile, judgment_preset),
        config,
        active_color_index,
    );
    CourseEvaluationPage {
        view: state,
        overview,
        stage: evaluation_stage,
        capture,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct GameplayBannerSyncKey {
    pub(super) screen: CurrentScreen,
    pub(super) window_px: (u32, u32),
    pub(super) mode: config::theme::GameplayBannerMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PostSelectStageKey {
    pub(super) stage_count: usize,
    pub(super) hidden_count: usize,
    pub(super) show_individual: bool,
    pub(super) video_banners: bool,
}

pub(super) fn sync_gameplay_banners(
    media: &mut DynamicMedia,
    assets: &mut RenderAssets,
    backend: &mut renderer_backend::Backend,
    state: &GameplayState,
    mode: config::theme::GameplayBannerMode,
) {
    let visible_paths: SmallVec<[&Path; 2]> = state.presentation.visible_banner_paths(&state.stage)
        .into_iter()
        .flatten()
        .collect();
    let desired_paths = if mode.looped().is_some() {
        independent_banner_video_paths(&visible_paths, gameplay_background_video_path(state))
    } else {
        SmallVec::new()
    };
    media.sync_active_banner_videos(
        assets,
        backend,
        &desired_paths,
        mode.looped().unwrap_or(false),
    );
}

pub(super) fn prewarm_gameplay_banners(
    media: &mut DynamicMedia,
    assets: &mut RenderAssets,
    backend: &mut renderer_backend::Backend,
    state: &GameplayState,
    mode: config::theme::GameplayBannerMode,
) {
    let visible_paths: SmallVec<[&Path; 2]> = state.presentation.visible_banner_paths(&state.stage)
        .into_iter()
        .flatten()
        .collect();

    // A gameplay entry or restart owns a fresh playback interval. Retire menu or
    // previous-attempt decoders before restoring the first-frame posters.
    media.sync_active_banner_videos(assets, backend, &[], false);
    for path in &visible_paths {
        if deadlib_assets::dynamic::is_dynamic_video_path(path) {
            if let Err(e) =
                deadsync_assets::dynamic_media::set_banner_texture_for_path(
                    assets, backend, path, banner_cache_options(),
                )
            {
                warn!(
                    "Failed to reset gameplay banner poster '{}': {e:?}",
                    path.display()
                );
            }
        } else {
            media_cache::ensure_banner_texture(assets, backend, path, banner_cache_options);
        }
    }
    if let Some(looped) = mode.looped() {
        let desired_paths =
            independent_banner_video_paths(&visible_paths, gameplay_background_video_path(state));
        media.sync_active_banner_videos(assets, backend, &desired_paths, looped);
    }
}

pub(super) fn gameplay_background_video_path(state: &GameplayState) -> Option<&Path> {
    let background = state.presentation.background();
    background.background_allow_video
        .then_some(background.current_background_path.as_deref())
        .flatten()
        .filter(|path| deadlib_assets::dynamic::is_dynamic_video_path(path))
}

pub(super) fn independent_banner_video_paths<'a>(
    visible_paths: &[&'a Path],
    background_video_path: Option<&Path>,
) -> SmallVec<[&'a Path; 2]> {
    visible_paths
        .iter()
        .copied()
        .filter(|path| Some(*path) != background_video_path)
        .collect()
}

pub(super) fn prewarm_gameplay_text_layout_cache(
    assets: &RenderAssets,
    metrics: &Metrics,
    cache: &mut compose::TextLayoutCache,
    compose_scratch: &mut compose::ComposeScratch,
    actor_scratch: &mut Vec<Actor>,
    state: &mut GameplayState,
    config: &config::app_config::Config,
    edit_measure_text: bool,
) {
    let started = Instant::now();
    // Gameplay prewarm owns the whole cache for the next song, so start from an
    // empty working set instead of scan-pruning stale entries from older screens.
    cache.clear();
    cache.configure(GAMEPLAY_TEXT_LAYOUT_CACHE_LIMIT);
    cache.begin_frame_stats(true);
    compose_scratch.clear_retained_frames();

    state.stage.prewarm_song_texture_bindings(assets);
    state.presentation.refresh_frame(&mut state.stage, config);
    state.presentation.prewarm_assets();
    let fonts = assets.fonts();
    // Build the representative opening frame in the App-owned actor buffer.
    // Any song-specific capacity growth is therefore paid at this transition
    // boundary and retained for the first live frame instead of being repeated
    // in a temporary Vec and then again during gameplay.
    actor_scratch.clear();
    let segments = crate::gameplay_runtime::push_actors(
        actor_scratch,
        state,
        assets,
        GameplayRenderView::default(),
        arrow_effect_time_seconds(started),
        (),
    );
    let actor_segments = segments.segments(state.song_frame(), actor_scratch);
    let mut render = compose::build_passes(
        actor_segments,
        state.render_targets(),
        [0.0, 0.0, 0.0, 1.0],
        metrics,
        fonts,
        0.0,
        cache,
        compose_scratch,
        assets.texture_context(),
        Some(state.actor_resources()),
    );
    compose_scratch.recycle_frame(&mut render);
    actor_scratch.clear();
    state.presentation.prewarm_text(
        &state.stage, &state.lobby_session,
        GameplayTextPrewarm { cache, scratch: compose_scratch, assets, edit_measure_text },
    );
    // Keep a bounded song-local allowance for genuinely dynamic values. Reserving
    // it here avoids layout-arena growth and all pruning during live gameplay.
    cache.lock_growth_with_reserve(GAMEPLAY_TEXT_LAYOUT_LIVE_RESERVE);

    let stats = cache.frame_stats();
    let actor_resources = state.actor_resources().stats();
    let retained_frames = compose_scratch.retained_frame_stats();
    debug!(
        "Gameplay cache prewarm: text_entries={} shared={} actor_textures={} actor_misses={} actor_saturated={} retained_entries={} retained_misses={} retained_saturated={} elapsed_ms={:.3}",
        stats.owned_entries,
        stats.shared_aliases,
        actor_resources.textures,
        actor_resources.texture_misses,
        actor_resources.texture_saturated,
        retained_frames.entries,
        retained_frames.misses,
        retained_frames.saturated,
        started.elapsed().as_secs_f64() * 1000.0,
    );
    compose_scratch.reset_retained_frame_stats();
}

#[inline(always)]
pub(super) fn arrow_effect_time_seconds(at: Instant) -> f64 {
    deadlib_platform::uptime::since_start(at).as_secs_f64()
}

pub(super) fn app_path_view(path: PathBuf) -> AppPathView {
    AppPathView {
        display: Arc::from(deadlib_platform::dirs::path_shorthand(&path)),
        path,
    }
}

#[cfg(test)]
pub(super) fn wheel_banner_path(entry: Option<&MusicWheelEntry>) -> Option<PathBuf> {
    match entry {
        Some(MusicWheelEntry::Song(song)) => song.banner_path.clone(),
        Some(MusicWheelEntry::PackHeader { banner_path, .. }) => {
            banner_path.as_deref().map(Path::to_path_buf)
        }
        Some(MusicWheelEntry::Random(_)) | None => None,
    }
}

pub(super) fn app_paths_view(dirs: &AppDirs) -> AppPathsView {
    AppPathsView {
        data: app_path_view(dirs.data_dir.clone()),
        cache: app_path_view(dirs.cache_dir.clone()),
        songs: app_path_view(dirs.songs_dir()),
        courses: app_path_view(dirs.courses_dir()),
        profiles: app_path_view(dirs.profiles_root()),
        screenshots: app_path_view(dirs.screenshots_dir()),
        log_file: app_path_view(dirs.log_path()),
        config_file: app_path_view(dirs.config_path()),
    }
}

/// Texture key for a pack's banner.
///
/// Derived from the pack id rather than the URL: ids are short, stable, and
/// bounded by the catalog, where URLs are long and would leak one entry of
/// unreclaimable texture metadata each (deadlib-assets has no
/// `remove_texture_dims`).
pub(super) fn pack_banner_texture_key(pack_id: u64) -> String {
    format!("smo-banner/{pack_id}")
}

pub(super) fn options_song_pack_view() -> Vec<OptionsSongPackView> {
    deadsync_simfile::runtime_cache::get_song_cache()
        .iter()
        .map(|pack| OptionsSongPackView {
            group_name: pack.group_name.clone(),
            display_name: pack.name.clone(),
            songs: pack.songs.clone(),
        })
        .collect()
}

pub(super) fn options_pack_sync_view() -> OptionsPackSyncView {
    let play_style = profile::get_session_play_style();
    let max_difficulty = deadsync_chart::STANDARD_DIFFICULTY_COUNT.saturating_sub(1);
    OptionsPackSyncView {
        target_chart_type: play_style.chart_type().to_owned(),
        preferred_difficulty_index: profile::get()
            .last_played(play_style)
            .difficulty_index
            .min(max_difficulty),
    }
}

pub(super) fn noteskin_catalog_view(dirs: &AppDirs) -> NoteskinCatalogView {
    let roots = dirs.noteskin_roots();
    let game = if profile::get_session_play_style().is_pump() {
        "pump"
    } else {
        "dance"
    };
    let mut names = deadsync_noteskin::itg::discover_skins(&roots, game);
    if game == "dance" {
        for pack in deadsync_assets::noteskin::pack_catalog().iter() {
            for skin in &pack.manifest.skins {
                if !names.contains(&skin.id) {
                    names.push(skin.id.clone());
                }
            }
        }
    }
    NoteskinCatalogView { names }
}

pub(super) const fn bookkeeping_view(bookkeeping: crate::coin::Bookkeeping) -> BookkeepingView {
    BookkeepingView {
        coins_inserted: bookkeeping.coins_inserted,
        credits_spent: bookkeeping.credits_spent,
        plays_started: bookkeeping.plays_started,
        stages_played: bookkeeping.stages_played,
    }
}

pub(super) fn options_init_view(
    dirs: &AppDirs,
    audio: AudioOptionsView,
    bookkeeping: crate::coin::Bookkeeping,
    layout: deadsync_theme::system_options::SystemOptionsLayout,
    judgment_preset: JudgmentPalettePreset,
) -> OptionsInitRuntime {
    OptionsInitRuntime {
        config: config::runtime::get(),
        split_graphics: layout.split_graphics,
        service_order: layout.service_order,
        page_timing: layout.timing,
        judgment_palettes: (*deadsync_config::judgment_palettes::runtime_catalog(judgment_preset))
            .clone(),
        updater_capabilities: updater::capabilities(),
        app_paths: app_paths_view(dirs),
        audio,
        graphics: graphics::options_graphics_view(),
        song_packs: options_song_pack_view(),
        pack_sync: options_pack_sync_view(),
        noteskins: noteskin_catalog_view(dirs),
        machine_player_options: profile::machine_common_player_options(),
        smx_assignment: crate::smx_config::smx_assignment_view(),
        smx_gifs: crate::smx_config::smx_gif_catalog_view(),
        score_import_profiles: crate::options_runtime::score_import_profiles(),
        bookkeeping: bookkeeping_view(bookkeeping),
    }
}

