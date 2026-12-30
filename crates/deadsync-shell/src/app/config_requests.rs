use deadsync_config as config;
use deadsync_core::lights;
use deadsync_profile::compat as profile;
use deadsync_theme::app_requests::{
    AdvancedConfigRequest,
    CoinConfigRequest,
    CourseConfigRequest,
    GameplayConfigRequest,
    GameplayPadLights,
    GraphOrientation,
    GraphOrigin,
    LightsConfigRequest,
    LightsDriver,
    MachineConfigRequest,
    NullOrDieConfigRequest,
    NullOrDieGraph,
    OnlineConfigRequest,
    OptionsConfigRequest,
    QrLoginPolicy,
    SelectMusicConfigRequest,
    SrpgShopFolder,
    SyncKernel,
    SyncKernelTarget,
    TournamentConfigRequest,
};
use null_or_die::{BiasKernel, KernelTarget};

pub(super) fn execute_options(
    request: OptionsConfigRequest,
    input: &mut deadsync_input::keymap::InputState,
    set_locale: fn(deadsync_assets::language::LanguageBundle),
) -> Option<std::sync::Arc<str>> {
    use OptionsConfigRequest as Request;
    let mut updated_loading_label = None;

    match request {
        Request::Game(flag) => config::runtime_update::update_game_flag(flag),
        Request::Theme(flag) => config::runtime_update::update_theme_flag(flag),
        Request::Language(flag) => {
            config::runtime_update::update_language_flag(flag);
            let locale = deadsync_assets::language::resolve_locale(flag);
            let bundle = deadsync_assets::language::load(&locale);
            updated_loading_label = Some(
                bundle
                    .lookup("Common", "Loading")
                    .cloned()
                    .unwrap_or_else(|| std::sync::Arc::from("Loading")),
            );
            set_locale(bundle);
        }
        Request::LogLevel(level) => config::runtime_update::update_log_level(level),
        Request::LogToFile(enabled) => config::runtime_update::update_log_to_file(enabled),
        Request::FastNoteRendering(enabled) => {
            config::runtime_update::update_fast_note_rendering(enabled)
        }
        Request::GfxDebug(enabled) => config::runtime_update::update_gfx_debug(enabled),
        #[cfg(target_os = "windows")]
        Request::WindowsPadBackend(backend) => {
            config::runtime_update::update_windows_gamepad_backend(backend)
        }
        Request::UseFsrs(enabled) => config::runtime_update::update_use_fsrs(enabled),
        Request::AxisFix(enabled) => config::runtime_update::update_axis_fix(enabled),
        Request::ThreeKeyNavigation(enabled) => {
            config::runtime_update::update_three_key_navigation(enabled)
        }
        Request::ArcadeOptionsNavigation(enabled) => {
            config::runtime_update::update_arcade_options_navigation(enabled);
        }
        Request::OnlyDedicatedMenuButtons(enabled) => {
            config::runtime_update::update_only_dedicated_menu_buttons(enabled);
        }
        Request::SmxInput(enabled) => config::runtime_update::update_smx_input(enabled),
        Request::SmxPanelLights(enabled) => {
            config::runtime_update::update_smx_panel_lights(enabled)
        }
        Request::SmxManagesPadConfig(enabled) => {
            config::runtime_update::update_smx_manages_pad_config(enabled)
        }
        Request::SmxDefaultPadConfig(preset) => {
            config::runtime_update::update_smx_default_pad_config(preset)
        }
        Request::SmxDefaultLightBrightness(percent) => {
            config::runtime_update::update_smx_default_light_brightness(percent);
            profile::update_machine_default_light_brightness(
                percent,
                &crate::local_profiles::machine_player_options_fallback(),
            );
        }
        Request::SmxPadGifsPack(pack) => config::runtime_update::update_smx_pad_gifs_pack(pack),
        Request::SmxJudgeGifsPack(pack) => config::runtime_update::update_smx_judge_gifs_pack(pack),
        Request::SmxIdleLightsBlack(enabled) => {
            config::runtime_update::update_smx_idle_lights_black(enabled)
        }
        Request::VisualDelayMillis(millis) => {
            config::runtime_update::update_visual_delay_seconds(millis as f32 / 1000.0);
        }
        Request::InputDebounceMillis(millis) => {
            let seconds = millis as f32 / 1000.0;
            config::runtime_update::update_input_debounce_seconds(seconds);
            input.set_debounce_seconds(seconds);
        }
    }
    updated_loading_label
}

pub(super) fn execute_coin(request: CoinConfigRequest) {
    use CoinConfigRequest as Request;

    match request {
        Request::Mode(mode) => config::runtime_update::update_coin_mode(mode),
        Request::CoinsPerCredit(coins) => config::runtime_update::update_coins_per_credit(coins),
        Request::SongsPerPlay(songs) => config::runtime_update::update_songs_per_play(songs),
        Request::EventMode(enabled) => config::runtime_update::update_event_mode(enabled),
        Request::PremiumFreeMinutes(minutes) => {
            config::runtime_update::update_premium_free_minutes(minutes)
        }
        Request::PremiumFreeGraceSeconds(seconds) => {
            config::runtime_update::update_premium_free_grace_seconds(seconds);
        }
        Request::ContinueOnGiveUp(enabled) => {
            config::runtime_update::update_continue_on_give_up(enabled)
        }
        Request::LongSongSeconds(seconds) => {
            config::runtime_update::update_long_song_seconds(seconds)
        }
        Request::MarathonSongSeconds(seconds) => {
            config::runtime_update::update_marathon_song_seconds(seconds)
        }
    }
}

pub(super) fn execute_lights(request: LightsConfigRequest) {
    use LightsConfigRequest as Request;

    match request {
        Request::Driver(driver) => config::runtime_update::update_lights_driver(match driver {
            LightsDriver::Off => lights::DriverKind::Off,
            LightsDriver::Snek => lights::DriverKind::Snek,
            LightsDriver::Litboard => lights::DriverKind::Litboard,
            LightsDriver::Win32Serial => lights::DriverKind::Win32Serial,
            LightsDriver::Fusion => lights::DriverKind::Fusion,
            LightsDriver::Gpb => lights::DriverKind::Gpb,
            LightsDriver::PacDrive => lights::DriverKind::PacDrive,
            LightsDriver::PiuioLeds => lights::DriverKind::PiuioLeds,
            LightsDriver::Itgio => lights::DriverKind::Itgio,
            LightsDriver::HidBlueDot => lights::DriverKind::HidBlueDot,
            LightsDriver::Stac2 => lights::DriverKind::Stac2,
            LightsDriver::MinimaidHid => lights::DriverKind::MinimaidHid,
        }),
        Request::GameplayPadLights(mode) => {
            config::runtime_update::update_lights_gameplay_pad_lights(match mode {
                GameplayPadLights::Input => lights::GameplayPadLightMode::Input,
                GameplayPadLights::Chart => lights::GameplayPadLightMode::Chart,
            })
        }
        Request::SimplifyBass(enabled) => {
            config::runtime_update::update_lights_simplify_bass(enabled)
        }
    }
}

pub(super) fn execute_advanced(request: AdvancedConfigRequest) {
    use AdvancedConfigRequest as Request;

    match request {
        Request::DefaultFailType(fail_type) => {
            config::runtime_update::update_default_fail_type(fail_type)
        }
        Request::BannerCache(enabled) => config::runtime_update::update_banner_cache(enabled),
        Request::CdTitleCache(enabled) => config::runtime_update::update_cdtitle_cache(enabled),
        Request::SongParsingThreads(threads) => {
            config::runtime_update::update_song_parsing_threads(threads)
        }
        Request::CacheSongs(enabled) => config::runtime_update::update_cache_songs(enabled),
        Request::FastLoad(enabled) => config::runtime_update::update_fastload(enabled),
        Request::AllowSongDeletion(enabled) => {
            config::runtime_update::update_allow_song_deletion(enabled)
        }
    }
}

pub(super) fn execute_course(request: CourseConfigRequest) {
    use CourseConfigRequest as Request;

    match request {
        Request::ShowRandom(enabled) => config::runtime_update::update_show_random_courses(enabled),
        Request::ShowMostPlayed(enabled) => {
            config::runtime_update::update_show_most_played_courses(enabled)
        }
        Request::ShowIndividualScores(enabled) => {
            config::runtime_update::update_show_course_individual_scores(enabled);
        }
        Request::AutosubmitIndividual(enabled) => {
            config::runtime_update::update_autosubmit_course_scores_individually(enabled);
        }
        Request::AutosubmitPostFailPasses(enabled) => {
            config::runtime_update::update_autosubmit_course_post_fail_passes(enabled);
        }
    }
}

pub(super) fn execute_gameplay(request: GameplayConfigRequest) {
    use GameplayConfigRequest as Request;

    match request {
        Request::BackgroundBrightnessTenths(tenths) => {
            config::runtime_update::update_bg_brightness(f32::from(tenths.min(10)) / 10.0);
        }
        Request::CenterPlayerOneNotefield(enabled) => {
            config::runtime_update::update_center_1player_notefield(enabled);
        }
        Request::NoteScrollClock(clock) => config::runtime_update::update_note_scroll_clock(clock),
        Request::SongLuaMode(mode) => config::runtime_update::update_song_lua_mode(mode),
        Request::BannerMode(mode) => config::runtime_update::update_gameplay_banner_mode(mode),
        Request::ZmodRatingBoxText(enabled) => {
            config::runtime_update::update_zmod_rating_box_text(enabled)
        }
        Request::ShowBpmDecimal(enabled) => {
            config::runtime_update::update_show_bpm_decimal(enabled)
        }
        Request::BpmNearField(near_field) => {
            let position = if near_field {
                config::theme::GameplayBpmPosition::NearField
            } else {
                config::theme::GameplayBpmPosition::TopCenter
            };
            config::runtime_update::update_gameplay_bpm_position(position);
        }
        Request::DelayedBack(enabled) => config::runtime_update::update_delayed_back(enabled),
        Request::AutoScreenshotMask(mask) => {
            config::runtime_update::update_auto_screenshot_eval(mask)
        }
    }
}

pub(super) fn execute_tournament(request: TournamentConfigRequest) {
    use TournamentConfigRequest as Request;

    match request {
        Request::Enabled(enabled) => {
            config::runtime_update::update_tournament_mode_enabled(enabled)
        }
        Request::ScoringSystem(scoring_system) => {
            config::runtime_update::update_tournament_scoring_system(scoring_system);
        }
        Request::StepStats(show) => config::runtime_update::update_tournament_step_stats(show),
        Request::EnforceNoCmod(enabled) => {
            config::runtime_update::update_tournament_enforce_no_cmod(enabled)
        }
    }
}

pub(super) fn execute_machine(request: MachineConfigRequest) {
    use MachineConfigRequest as Request;

    match request {
        Request::ShowSelectProfile(enabled) => {
            config::runtime_update::update_machine_show_select_profile(enabled)
        }
        Request::ShowSelectColor(enabled) => {
            config::runtime_update::update_machine_show_select_color(enabled)
        }
        Request::ShowSelectStyle(enabled) => {
            config::runtime_update::update_machine_show_select_style(enabled)
        }
        Request::PreferredPlayStyle(style) => {
            config::runtime_update::update_machine_preferred_style(style)
        }
        Request::ShowSelectPlayMode(enabled) => {
            config::runtime_update::update_machine_show_select_play_mode(enabled);
        }
        Request::PreferredPlayMode(mode) => {
            config::runtime_update::update_machine_preferred_play_mode(mode)
        }
        Request::Font(font) => config::runtime_update::update_machine_font(font),
        Request::BarColor(color) => config::runtime_update::update_machine_bar_color(color),
        Request::EvaluationStyle(style) => {
            config::runtime_update::update_machine_evaluation_style(style)
        }
        Request::ShowEvaluationSummary(enabled) => {
            config::runtime_update::update_machine_show_eval_summary(enabled);
        }
        Request::EasterEggs(enabled) => config::runtime_update::update_machine_easter_eggs(enabled),
        Request::ChristmasMode(enabled) => config::runtime_update::update_christmas_mode(enabled),
        Request::NiceSound(enabled) => config::runtime_update::update_machine_nice_sound(enabled),
        Request::ShowNameEntry(enabled) => {
            config::runtime_update::update_machine_show_name_entry(enabled)
        }
        Request::ShowGameover(enabled) => {
            config::runtime_update::update_machine_show_gameover(enabled)
        }
        Request::MenuMusic(enabled) => config::runtime_update::update_menu_music(enabled),
        Request::VisualStyle(style) => config::runtime_update::update_visual_style(style),
        Request::SrpgVariant(variant) => config::runtime_update::update_srpg_variant(variant),
        Request::EnableReplays(enabled) => {
            config::runtime_update::update_machine_enable_replays(enabled)
        }
        Request::EnableHeartRateMonitors(enabled) => {
            config::runtime_update::update_machine_enable_heart_rate_monitors(enabled);
        }
        Request::AllowPerPlayerGlobalOffsets(enabled) => {
            config::runtime_update::update_machine_allow_per_player_global_offsets(enabled);
        }
        Request::PackIniOffsets(enabled) => {
            config::runtime_update::update_machine_pack_ini_offsets(enabled)
        }
        Request::DefaultSyncOffset(offset) => {
            config::runtime_update::update_machine_default_sync_offset(offset)
        }
        Request::KeyboardFeatures(enabled) => {
            config::runtime_update::update_keyboard_features(enabled)
        }
        Request::ShowVideoBackgrounds(enabled) => {
            config::runtime_update::update_show_video_backgrounds(enabled)
        }
        Request::RandomBackgroundMode(mode) => {
            config::runtime_update::update_random_background_mode(mode)
        }
        Request::ShowVersionOverlay(enabled) => {
            config::runtime_update::update_show_version_overlay(enabled)
        }
        Request::VersionOverlaySide(side) => {
            config::runtime_update::update_version_overlay_side(side)
        }
        Request::ShowLocalIp(enabled) => config::runtime_update::update_show_local_ip(enabled),
        Request::WriteCurrentScreen(enabled) => {
            config::runtime_update::update_write_current_screen(enabled)
        }
    }
}

pub(super) fn execute_null_or_die(request: NullOrDieConfigRequest) {
    use NullOrDieConfigRequest as Request;

    match request {
        Request::SyncGraph(graph) => {
            config::runtime_update::update_null_or_die_sync_graph(match graph {
                NullOrDieGraph::Frequency => config::theme::SyncGraphMode::Frequency,
                NullOrDieGraph::BeatIndex => config::theme::SyncGraphMode::BeatIndex,
                NullOrDieGraph::PostKernelFingerprint => {
                    config::theme::SyncGraphMode::PostKernelFingerprint
                }
            })
        }
        Request::GraphOrientation(orientation) => {
            config::runtime_update::update_null_or_die_graph_orientation(match orientation {
                GraphOrientation::Vertical => null_or_die::GraphOrientation::Vertical,
                GraphOrientation::Horizontal => null_or_die::GraphOrientation::Horizontal,
            });
        }
        Request::GraphOrigin(origin) => {
            config::runtime_update::update_null_or_die_graph_origin(match origin {
                GraphOrigin::Bottom => config::null_or_die::GraphOrigin::Bottom,
                GraphOrigin::Top => config::null_or_die::GraphOrigin::Top,
            })
        }
        Request::ConfidencePercent(percent) => {
            config::runtime_update::update_null_or_die_confidence_percent(percent);
        }
        Request::CacheResults(enabled) => {
            config::runtime_update::update_null_or_die_cache_results(enabled)
        }
        Request::PackSyncThreads(threads) => {
            config::runtime_update::update_null_or_die_pack_sync_threads(threads)
        }
        Request::FingerprintTenths(tenths) => {
            config::runtime_update::update_null_or_die_fingerprint_ms(f64::from(tenths) / 10.0);
        }
        Request::WindowTenths(tenths) => {
            config::runtime_update::update_null_or_die_window_ms(f64::from(tenths) / 10.0);
        }
        Request::StepTenths(tenths) => {
            config::runtime_update::update_null_or_die_step_ms(f64::from(tenths) / 10.0)
        }
        Request::MagicOffsetTenths(tenths) => {
            config::runtime_update::update_null_or_die_magic_offset_ms(f64::from(tenths) / 10.0);
        }
        Request::KernelTarget(target) => {
            config::runtime_update::update_null_or_die_kernel_target(match target {
                SyncKernelTarget::Digest => KernelTarget::Digest,
                SyncKernelTarget::Accumulator => KernelTarget::Accumulator,
            })
        }
        Request::Kernel(kernel) => {
            config::runtime_update::update_null_or_die_kernel_type(match kernel {
                SyncKernel::Rising => BiasKernel::Rising,
                SyncKernel::Loudest => BiasKernel::Loudest,
            })
        }
        Request::FullSpectrogram(enabled) => {
            config::runtime_update::update_null_or_die_full_spectrogram(enabled)
        }
    }
}

/// Returns whether a setting Requestline connects with changed.
pub(super) fn execute_online(request: OnlineConfigRequest) -> bool {
    use OnlineConfigRequest as Request;

    match request {
        Request::TwitchChat(options) => config::runtime_update::update_twitch_chat(options),
        Request::Requestline(options) => {
            let before = config::runtime::get().requestline;
            config::runtime_update::update_requestline(options);
            // Only on/off and the profile change the connection; the alert
            // settings are read where alerts are shown.
            return (before.enabled, before.side) != (options.enabled, options.side);
        }
        Request::EnableGrooveStats(enabled) => {
            config::runtime_update::update_enable_groovestats(enabled)
        }
        Request::ShowSrpgShop(enabled) => config::runtime_update::update_show_srpg_shop(enabled),
        Request::SrpgShopFolder(folder) => {
            config::runtime_update::update_srpg_shop_folder(match folder {
                SrpgShopFolder::Unlocks => config::theme::SrpgShopFolder::Unlocks,
                SrpgShopFolder::Shops => config::theme::SrpgShopFolder::Shops,
                SrpgShopFolder::Faction => config::theme::SrpgShopFolder::Faction,
            })
        }
        Request::EnableBoogieStats(enabled) => {
            config::runtime_update::update_enable_boogiestats(enabled)
        }
        Request::AutoPopulateScores(enabled) => {
            config::runtime_update::update_auto_populate_gs_scores(enabled)
        }
        Request::AutoDownloadUnlocks(enabled) => {
            config::runtime_update::update_auto_download_unlocks(enabled)
        }
        Request::SeparateUnlocksByPlayer(enabled) => {
            config::runtime_update::update_separate_unlocks_by_player(enabled);
        }
        Request::GrooveStatsQrLogin(policy) => {
            config::runtime_update::update_groovestats_qr_login_when(match policy {
                QrLoginPolicy::Always => config::theme::GrooveStatsQrLoginWhen::Always,
                QrLoginPolicy::Sometimes => {
                    config::theme::GrooveStatsQrLoginWhen::Sometimes
                }
                QrLoginPolicy::Disabled => {
                    config::theme::GrooveStatsQrLoginWhen::Disabled
                }
            });
        }
        Request::GrooveStatsScoreboxBoards(mask) => {
            config::runtime_update::update_groovestats_scorebox_boards(mask);
        }
        Request::EnableArrowCloud(enabled) => {
            let before = config::runtime::get().enable_arrowcloud;
            config::runtime_update::update_enable_arrowcloud(enabled);
            // Requestline is an ArrowCloud feature and stops with it.
            return before != enabled;
        }
        Request::EnableHardTechArena(enabled) => {
            config::runtime_update::update_enable_hard_tech_arena(enabled);
        }
        Request::EnableGolf(enabled) => {
            if config::runtime::get().enable_golf != enabled {
                config::runtime_update::update_enable_golf(enabled);
                if enabled {
                    // Turning golf on should change something visible: default the
                    // wheel par badges to on. Turning it off leaves saved choices
                    // alone, since the master switch already hides every golf display.
                    config::runtime_update::update_select_music_show_golf_pars(true);
                }
            }
        }
        Request::ArrowCloudRegularBoards(enabled) => {
            config::runtime_update::update_arrowcloud_regular_boards(enabled);
        }
        Request::ArrowCloudEventBoards(enabled) => {
            config::runtime_update::update_arrowcloud_event_boards(enabled);
        }
        Request::SubmitArrowCloudFails(enabled) => {
            config::runtime_update::update_submit_arrowcloud_fails(enabled)
        }
        Request::ShowArrowCloudResultDialogs(enabled) => {
            config::runtime_update::update_show_arrowcloud_result_dialogs(enabled);
        }
        Request::ArrowCloudQrLogin(policy) => {
            config::runtime_update::update_arrowcloud_qr_login_when(match policy {
                QrLoginPolicy::Always => config::theme::ArrowCloudQrLoginWhen::Always,
                QrLoginPolicy::Sometimes => {
                    config::theme::ArrowCloudQrLoginWhen::Sometimes
                }
                QrLoginPolicy::Disabled => config::theme::ArrowCloudQrLoginWhen::Disabled,
            });
        }
        Request::ShareRips(enabled) => config::runtime_update::update_share_rips(enabled),
    }
    false
}

pub(super) fn execute_select_music(request: SelectMusicConfigRequest) {
    use SelectMusicConfigRequest as Request;

    match request {
        Request::ShowBanners(enabled) => {
            config::runtime_update::update_show_select_music_banners(enabled)
        }
        Request::ShowVideoBanners(enabled) => {
            config::runtime_update::update_show_select_music_video_banners(enabled);
        }
        Request::ShowBreakdown(enabled) => {
            config::runtime_update::update_show_select_music_breakdown(enabled)
        }
        Request::BreakdownStyle(style) => {
            config::runtime_update::update_select_music_breakdown_style(style)
        }
        Request::TranslatedTitles(enabled) => {
            config::runtime_update::update_translated_titles(enabled)
        }
        Request::WheelSwitchSpeed(speed) => {
            config::runtime_update::update_music_wheel_switch_speed(speed)
        }
        Request::WheelStyle(style) => {
            config::runtime_update::update_select_music_wheel_style(style)
        }
        Request::DifficultyColors(scheme) => {
            config::runtime_update::update_difficulty_color_scheme(scheme)
        }
        Request::HideInactiveSeries(enabled) => {
            config::runtime_update::update_hide_inactive_series(enabled)
        }
        Request::DefaultSort(sort) => {
            config::runtime_update::update_select_music_default_sort(sort)
        }
        Request::LastSort(sort) => config::runtime_update::update_select_music_last_sort(sort),
        Request::SeriesSource(source) => {
            config::runtime_update::update_select_music_series_source(source)
        }
        Request::SongSelectBackground(mode) => {
            config::runtime_update::update_select_music_song_select_bg_mode(mode);
        }
        Request::AllowProfileSwitch(enabled) => {
            config::runtime_update::update_allow_switch_profile_in_menu(enabled);
        }
        Request::ShowCdTitles(enabled) => {
            config::runtime_update::update_show_select_music_cdtitles(enabled)
        }
        Request::ShowWheelGrades(enabled) => {
            config::runtime_update::update_show_music_wheel_grades(enabled)
        }
        Request::ShowWheelLamps(enabled) => {
            config::runtime_update::update_show_music_wheel_lamps(enabled)
        }
        Request::ItlRankMode(mode) => {
            config::runtime_update::update_select_music_itl_rank_mode(mode)
        }
        Request::WheelScoreMode(value) => {
            config::runtime_update::update_select_music_wheel_score_mode(value)
        }
        Request::WheelScoreType(value) => {
            config::runtime_update::update_select_music_wheel_score_type(value)
        }
        Request::WheelShowFails(value) => {
            config::runtime_update::update_select_music_wheel_show_fails(value)
        }
        Request::WheelItlPoints(value) => {
            config::runtime_update::update_select_music_wheel_itl_points(value)
        }
        Request::ShowGolfPars(enabled) => {
            config::runtime_update::update_select_music_show_golf_pars(enabled);
        }
        Request::NewPackMode(mode) => {
            config::runtime_update::update_select_music_new_pack_mode(mode)
        }
        Request::ShowFolderStats(enabled) => {
            config::runtime_update::update_show_select_music_folder_stats(enabled)
        }
        Request::PatternInfoMode(mode) => {
            config::runtime_update::update_select_music_pattern_info_mode(mode)
        }
        Request::StepArtistBoxMode(mode) => {
            config::runtime_update::update_select_music_step_artist_box_mode(mode)
        }
        Request::ShowPreviews(enabled) => {
            config::runtime_update::update_show_select_music_previews(enabled)
        }
        Request::ShowPreviewMarker(enabled) => {
            config::runtime_update::update_show_select_music_preview_marker(enabled);
        }
        Request::PreviewLoop(enabled) => {
            config::runtime_update::update_select_music_preview_loop(enabled)
        }
        Request::PreviewStartsImmediately(enabled) => {
            config::runtime_update::update_select_music_preview_starts_immediately(enabled);
        }
        Request::ShowGameplayTimer(enabled) => {
            config::runtime_update::update_show_select_music_gameplay_timer(enabled);
        }
        Request::ShowStageDisplay(enabled) => {
            config::runtime_update::update_show_select_music_stage_display(enabled);
        }
        Request::ShowScorebox(enabled) => {
            config::runtime_update::update_show_select_music_scorebox(enabled)
        }
        Request::ScoreboxPlacement(mode) => {
            config::runtime_update::update_select_music_scorebox_placement(mode)
        }
        Request::ScoreboxEventsFirst(enabled) => {
            config::runtime_update::update_select_music_scorebox_events_first(enabled);
        }
        Request::ChartInfoMask(mask) => {
            config::runtime_update::update_select_music_chart_info_peak_nps(mask & (1 << 0) != 0);
            config::runtime_update::update_select_music_chart_info_effective_bpm(
                mask & (1 << 1) != 0,
            );
            config::runtime_update::update_select_music_chart_info_matrix_rating(
                mask & (1 << 2) != 0,
            );
        }
    }
}
