use super::*;

impl App {
    pub(super) fn drain_theme_effects(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Box<dyn Error>> {
        let mut effects = std::mem::take(&mut self.theme_effect_scratch);
        let result = effects
            .drain(..)
            .try_for_each(|effect| self.handle_single_action(effect, event_loop));
        self.theme_effect_scratch = effects;
        result
    }

    pub(super) fn handle_action(
        &mut self,
        action: ThemeEffect,
        event_loop: &ActiveEventLoop,
    ) -> Result<(), Box<dyn Error>> {
        match action {
            ThemeEffect::Batch(effects) => {
                debug_assert!(
                    effects
                        .iter()
                        .all(|effect| !matches!(effect, ThemeEffect::None | ThemeEffect::Batch(_)))
                );
                // Route each effect after applying the previous one so navigation
                // observes state mutations made earlier in the source sequence.
                for effect in effects {
                    self.handle_single_action(effect, event_loop)?;
                }
                Ok(())
            }
            action => self.handle_single_action(action, event_loop),
        }
    }

    pub(super) fn handle_single_action(
        &mut self,
        action: ThemeEffect,
        event_loop: &ActiveEventLoop,
    ) -> Result<(), Box<dyn Error>> {
        if let Some(gameplay_action) = gameplay_action_for_effect(&action) {
            self.handle_gameplay_action(gameplay_action, event_loop);
            return Ok(());
        }

        let commands = match action {
            ThemeEffect::None => Vec::new(),
            ThemeEffect::Batch(_) => unreachable!("batched effects must be flat"),
            ThemeEffect::Navigate(screen) => {
                self.handle_navigation_action(screen);
                Vec::new()
            }
            ThemeEffect::NavigateNoFade(screen) => {
                self.handle_immediate_navigation(screen, event_loop);
                return Ok(());
            }
            ThemeEffect::LeaveEvaluation => {
                self.leave_evaluation();
                Vec::new()
            }
            ThemeEffect::Exit => self.handle_process_exit(ProcessExitRequest::Exit),
            ThemeEffect::Shutdown => self.handle_process_exit(ProcessExitRequest::Shutdown),
            ThemeEffect::UiCue(cue) => {
                audio_requests::execute(&mut self.audio, &self.ui_sfx, AudioRequest::PlayUiCue(cue));
                Vec::new()
            }
            ThemeEffect::Runtime(request) => match request {
                RuntimeRequest::GameplayAction(_) => {
                    unreachable!("gameplay actions must be normalized before runtime execution")
                }
                RuntimeRequest::SongLaunch(request) => {
                    self.request_stage_launch(
                        CurrentScreen::SelectMusic,
                        request.map_selection(StageSelection::Song),
                    );
                    Vec::new()
                }
                RuntimeRequest::CourseLaunch(request) => {
                    self.request_stage_launch(
                        CurrentScreen::SelectCourse,
                        request.map_selection(StageSelection::Course),
                    );
                    Vec::new()
                }
                RuntimeRequest::StartReplay(replay) => {
                    if self.queue_replay_stage(replay) {
                        self.handle_navigation_action(CurrentScreen::Gameplay);
                    }
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::LinkArrowCloud {
                    profile_id,
                    display_name,
                }) => {
                    self.link_online_profile(
                        CurrentScreen::ArrowCloudLogin,
                        profile_id,
                        display_name,
                    );
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::LinkGrooveStats {
                    profile_id,
                    display_name,
                }) => {
                    self.link_online_profile(
                        CurrentScreen::GrooveStatsLogin,
                        profile_id,
                        display_name,
                    );
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::Screenshot(side)) => {
                    self.state.shell.screenshot.request(side);
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::Banner(path)) => {
                    self.execute_command(Command::SetBanner(path), event_loop);
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::CdTitle(path)) => {
                    self.execute_command(Command::SetCdTitle(path), event_loop);
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::PackBanner(path)) => {
                    self.execute_command(Command::SetPackBanner(path), event_loop);
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::WheelItemBackgrounds(
                    paths,
                )) => {
                    self.execute_command(Command::SetWheelItemBackgrounds(paths), event_loop);
                    Vec::new()
                }
                RuntimeRequest::Media(MediaRequest::DensityGraph {
                    slot,
                    chart_opt,
                }) => {
                    self.execute_command(Command::SetDensityGraph { slot, chart_opt }, event_loop);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::FetchGrade(hash)) => {
                    self.execute_command(Command::FetchOnlineGrade(hash), event_loop);
                    Vec::new()
                }
                RuntimeRequest::Debug(DebugRequest::WriteFsrDump) => {
                    let path = self.dirs.fsr_dump_path();
                    match self.fsr_monitor.write_debug_dump(&path) {
                        Ok(()) => {
                            info!("Wrote FSR debug dump to '{}'", path.display());
                            self.state
                                .shell
                                .interaction
                                .show_message(format!("Wrote {}", path.display()), Instant::now());
                        }
                        Err(e) => {
                            warn!("Failed to write FSR debug dump: {e}");
                            self.state
                                .shell
                                .interaction
                                .show_message(format!("FSR dump failed: {e}"), Instant::now());
                        }
                    }
                    Vec::new()
                }
                RuntimeRequest::RestartGameplay => {
                    self.try_gameplay_restart(event_loop, "missed target");
                    Vec::new()
                }
                RuntimeRequest::ReloadSongLua => {
                    self.handle_song_lua_reload(event_loop);
                    Vec::new()
                }
                RuntimeRequest::Profile(request) => {
                    self.handle_profile_request(request);
                    Vec::new()
                }
                RuntimeRequest::Sync(SyncRequest::ApplySongOffset {
                    simfile_path,
                    delta_seconds,
                }) => {
                    let changes = [sync_offset::SongOffsetSyncChange {
                        simfile_path,
                        delta_seconds,
                    }];
                    let summary = self.save_song_offset_changes(&changes);
                    let written = written_song_offset_changes(&summary);
                    if !written.is_empty() {
                        self.sync_analysis.refresh_applied(&written);
                    }
                    if save_summary_needs_attention(&summary) {
                        self.state.shell.interaction.show_message(
                            format!("Song sync save incomplete: {}", save_summary_text(&summary)),
                            Instant::now(),
                        );
                    }
                    Vec::new()
                }
                RuntimeRequest::Sync(SyncRequest::StartAnalysis {
                    owner,
                    targets,
                    emit_freq_delta,
                }) => {
                    self.sync_analysis.start(owner, targets, emit_freq_delta);
                    Vec::new()
                }
                RuntimeRequest::Sync(SyncRequest::CancelAnalysis(owner)) => {
                    self.sync_analysis.cancel(owner);
                    Vec::new()
                }
                RuntimeRequest::Sync(SyncRequest::ApplySongOffsetBatch {
                    owner,
                    changes,
                }) => {
                    let summary = self.save_song_offset_changes(&changes);
                    let written = written_song_offset_changes(&summary);
                    if !written.is_empty() {
                        self.sync_analysis.refresh_applied(&written);
                    }
                    if save_summary_needs_attention(&summary) {
                        self.state.shell.interaction.show_message(
                            format!("Pack sync save incomplete: {}", save_summary_text(&summary)),
                            Instant::now(),
                        );
                    }
                    if owner == SyncOwner::ContentBrowserPack && summary.saved_files > 0 {
                        self.record_measured_pack(&summary);
                    }

                    let mut events = vec![SyncEvent::BatchSaveFinished { summary }];
                    match owner {
                        SyncOwner::SelectMusicSong
                        | SyncOwner::SelectMusicPack => {
                            self.state
                                .screens
                                .select_music_state
                                .apply_sync_analysis_events(owner, &mut events);
                        }
                        SyncOwner::OptionsPack => {
                            self.state
                                .screens
                                .options_state
                                .apply_sync_analysis_events(&mut events);
                        }
                        SyncOwner::ContentBrowserPack => {
                            self.state
                                .screens
                                .content_browser_state
                                .apply_sync_analysis_events(&mut events);
                        }
                    }
                    Vec::new()
                }
                RuntimeRequest::Audio(request) => {
                    audio_requests::execute(&mut self.audio, &self.ui_sfx, request);
                    Vec::new()
                }
                RuntimeRequest::SongSearch(request) => {
                    self.song_search.submit(request);
                    Vec::new()
                }
                RuntimeRequest::Content(request) => {
                    match request {
                        ContentRequest::ReloadLibrary {
                            songs_root,
                            courses_root,
                        } => self.content_reload.start_library(
                            songs_root,
                            courses_root,
                            self.audio.is_available(),
                        ),
                        ContentRequest::ReloadSongDirs {
                            songs_root,
                            pack_dirs,
                        } => self.content_reload.start_song_dirs(
                            songs_root,
                            pack_dirs,
                            self.audio.is_available(),
                        ),
                        ContentRequest::ReloadSong { simfile_path } => {
                            match crate::content_reload::reload_song(&simfile_path) {
                                Ok(song_packs) => {
                                    self.state
                                        .screens
                                        .select_music_state
                                        .refresh_from_song_packs(song_packs);
                                    audio_requests::execute(
                                        &mut self.audio,
                                        &self.ui_sfx,
                                        AudioRequest::PlayUiCue(UiCue::Change),
                                    );
                                    debug!(
                                        "Force-reloaded song from disk: {}",
                                        simfile_path.display()
                                    );
                                }
                                Err(error) => warn!(
                                    "Force reload failed for '{}': {error}",
                                    simfile_path.display()
                                ),
                            }
                        }
                        ContentRequest::DeleteSong { simfile_path } => {
                            let config = config::runtime::get();
                            let result = if config.allow_song_deletion {
                                let songs_root = self.dirs.songs_dir();
                                let roots = song_loading::collect_song_scan_roots(&songs_root);
                                crate::content_reload::delete_song(&simfile_path, &roots)
                            } else {
                                Err("AllowSongDeletion is disabled".to_owned())
                            };
                            match &result {
                                Ok(_) => debug!(
                                    "Permanently deleted song directory for: {}",
                                    simfile_path.display()
                                ),
                                Err(error) => warn!(
                                    "Song deletion failed for '{}': {error}",
                                    simfile_path.display()
                                ),
                            }
                            self.state
                                .screens
                                .select_music_state
                                .finish_song_deletion(result);
                        }
                        // Not gated on AllowSongDeletion. That option guards the
                        // music wheel's one-key song delete; this one comes from
                        // the Installed tab's own Start-then-confirm question, the
                        // way the ITGmania browser removes packs, and delete_pack
                        // keeps its own rules about what it may remove.
                        ContentRequest::DeletePack { group_name } => {
                            let songs_root = self.dirs.songs_dir();
                            let roots = song_loading::collect_song_scan_roots(&songs_root);
                            let result = crate::content_reload::delete_pack(
                                &group_name,
                                &roots,
                                &self.dirs.extra_song_roots(),
                            );
                            match &result {
                                Ok(done) if done.kept.is_empty() => {
                                    debug!(
                                        "Deleted pack '{group_name}': {} songs removed",
                                        done.removed
                                    );
                                }
                                Ok(done) => warn!(
                                    "Partly deleted pack '{group_name}': {} removed, {} left: {}",
                                    done.removed,
                                    done.kept.len(),
                                    done.kept.join("; ")
                                ),
                                Err(error) => {
                                    warn!("Pack deletion failed for '{group_name}': {error}");
                                }
                            }
                            self.state
                                .screens
                                .content_browser_state
                                .finish_pack_deletion(
                                    result
                                        .as_ref()
                                        .map(|done| done.removed)
                                        .map_err(Clone::clone),
                                );
                        }
                        ContentRequest::SetPackSync { group_name, itg } => {
                            let roots =
                                song_loading::collect_song_scan_roots(&self.dirs.songs_dir());
                            let result = crate::content_reload::set_pack_sync(
                                &group_name,
                                itg,
                                &roots,
                                &self.dirs.extra_song_roots(),
                            );
                            let recorded = if itg {
                                deadsync_chart::SyncPref::Itg
                            } else {
                                deadsync_chart::SyncPref::Null
                            };
                            // The live catalog takes the value at once, so it
                            // plays that way without rescanning the pack.
                            let told = result.map(|_| {
                                deadsync_simfile::runtime_cache::set_pack_sync_pref(
                                    &group_name,
                                    recorded,
                                );
                                if itg {
                                    "recorded as ITG (+9ms) in its Pack.ini".to_owned()
                                } else {
                                    "recorded as NULL (0ms) in its Pack.ini".to_owned()
                                }
                            });
                            match &told {
                                Ok(note) => debug!("Pack '{group_name}': {note}"),
                                Err(error) => {
                                    warn!("Could not set sync for '{group_name}': {error}");
                                }
                            }
                            self.state.screens.content_browser_state.finish_pack_sync(
                                &group_name,
                                told.is_ok().then_some(recorded),
                                told,
                            );
                        }
                        ContentRequest::MeasurePackSync { group_name } => {
                            // Proved again before any simfile is measured for
                            // saving: a pack the review could save into but
                            // not record would end up shifted twice.
                            let roots =
                                song_loading::collect_song_scan_roots(&self.dirs.songs_dir());
                            if let Err(error) = crate::content_reload::writable_pack(
                                &group_name,
                                &roots,
                                &self.dirs.extra_song_roots(),
                            ) {
                                self.state.screens.content_browser_state.finish_pack_sync(
                                    &group_name,
                                    None,
                                    Err(error),
                                );
                            } else {
                                let songs: Vec<Arc<SongData>> = {
                                    let cache = deadsync_simfile::runtime_cache::get_song_cache();
                                    let wanted = group_name.to_lowercase();
                                    cache
                                        .iter()
                                        .filter(|pack| pack.group_name.to_lowercase() == wanted)
                                        .flat_map(|pack| pack.songs.iter().cloned())
                                        .collect()
                                };
                                let view = options_pack_sync_view();
                                let request = self
                                    .state
                                    .screens
                                    .content_browser_state
                                    .begin_pack_measure(
                                        &group_name,
                                        &songs,
                                        &view.target_chart_type,
                                        view.preferred_difficulty_index,
                                    );
                                if let Some(SyncRequest::StartAnalysis {
                                    owner,
                                    targets,
                                    emit_freq_delta,
                                }) = request
                                {
                                    self.sync_analysis.start(owner, targets, emit_freq_delta);
                                }
                            }
                        }
                        ContentRequest::SkipReplayGain => {
                            self.apply_replaygain.request_cancel();
                        }
                        ContentRequest::ApplyReplayGain => {
                            self.apply_replaygain.start();
                        }
                    }
                    Vec::new()
                }
                RuntimeRequest::Graphics(request) => {
                    self.handle_graphics_change(request, event_loop)?;
                    Vec::new()
                }
                RuntimeRequest::Updater(request) => {
                    updater::execute(request, &self.dirs);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::ShowOverlay(mode)) => {
                    self.state.shell.set_overlay_mode(mode);
                    config::runtime_update::update_show_stats_mode(mode);
                    self.state.screens.options_state.sync_show_stats_mode(mode);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::MouseCursorHidden(
                    hidden,
                )) => {
                    if let Some(window) = &self.window {
                        window.set_cursor_visible(!hidden);
                    }
                    config::runtime_update::update_hide_mouse_cursor(hidden);
                    self.state
                        .screens
                        .options_state
                        .sync_hide_mouse_cursor(hidden);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::PersistColor(index)) => {
                    crate::smx_config::set_theme_color(index, self.theme_palette.underglow_rgba);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Overscan {
                    translate_x,
                    translate_y,
                    add_width,
                    add_height,
                }) => {
                    config::runtime_update::update_overscan(
                        translate_x,
                        translate_y,
                        add_width,
                        add_height,
                    );
                    space::set_overscan(translate_x, translate_y, add_width, add_height);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Advanced(request)) => {
                    config_requests::execute_advanced(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Coin(request)) => {
                    config_requests::execute_coin(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Course(request)) => {
                    config_requests::execute_course(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Gameplay(request)) => {
                    config_requests::execute_gameplay(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Lights(request)) => {
                    config_requests::execute_lights(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Machine(request)) => {
                    config_requests::execute_machine(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Mappings(request)) => {
                    crate::mappings::execute(request);
                    logical_input::with_keymap(|km| self.input.set_keymap(km));
                    // Rebinding a held time-control key can remove its system action,
                    // so its release would no longer clear the old held state.
                    let controls = self.state.shell.interaction.controls_mut();
                    controls.set_fast_forward(false);
                    controls.set_slow_down(false);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::NullOrDie(request)) => {
                    config_requests::execute_null_or_die(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Online(request)) => {
                    if config_requests::execute_online(request) {
                        self.requestline.settings_changed();
                    }
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Options(request)) => {
                    if let Some(language) = config_requests::execute_options(
                        request,
                        &mut self.input,
                        self.theme_locale.set_locale,
                    ) {
                        self.loading_label = language.tr_or("Common", "Loading", "Loading");
                        self.language = language;
                    }
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::SelectMusic(request)) => {
                    config_requests::execute_select_music(request);
                    Vec::new()
                }
                RuntimeRequest::Config(ConfigRequest::Tournament(request)) => {
                    config_requests::execute_tournament(request);
                    Vec::new()
                }
                RuntimeRequest::JudgmentPalettes(catalog) => {
                    if let Err(error) = deadsync_config::judgment_palettes::update_runtime_catalog(
                        self.theme_palette.judgment_preset,
                        |current| {
                            *current = catalog;
                            Ok(())
                        },
                    ) {
                        warn!("Failed to save judgment palettes: {error}");
                    }
                    Vec::new()
                }
                RuntimeRequest::Hardware(HardwareRequest::TestLightsAuto) => {
                    self.state.screens.test_lights_state.on_enter();
                    self.lights.set_test_auto_cycle();
                    Vec::new()
                }
                RuntimeRequest::Hardware(HardwareRequest::StepTestCabinet(
                    delta,
                )) => {
                    self.lights.step_test_cabinet(delta);
                    Vec::new()
                }
                RuntimeRequest::Hardware(HardwareRequest::StepTestButton(
                    delta,
                )) => {
                    self.lights.step_test_button(delta);
                    Vec::new()
                }
                RuntimeRequest::Hardware(HardwareRequest::AssignSmxPads {
                    p1_serial,
                    p2_serial,
                }) => {
                    crate::smx_config::set_smx_assignment(p1_serial, p2_serial);
                    Vec::new()
                }
                RuntimeRequest::Hardware(HardwareRequest::SwapSmxPads) => {
                    let _ = crate::smx_config::swap_smx_assignment();
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::SetSmxUnderglowTheme(enabled),
                ) => {
                    crate::smx_config::set_smx_underglow_theme(
                        enabled,
                        self.theme_palette.underglow_rgba,
                    );
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::SetSmxUnderglowGrb(grb),
                ) => {
                    crate::smx_config::set_smx_underglow_grb(
                        grb,
                        self.theme_palette.underglow_rgba,
                    );
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::ApplySmxPadPreset { pad, name },
                ) => {
                    if crate::smx_config::apply_smx_pad_preset(pad, &name) {
                        self.state
                            .screens
                            .select_music_state
                            .push_smx_pad_profile_event(SmxPadProfileEvent::Applied {
                                pad,
                                preset: true,
                                name,
                            });
                    }
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::ApplySmxPadConfig { pad, name },
                ) => {
                    if crate::smx_config::apply_smx_saved_pad_config(pad, &name) {
                        self.state
                            .screens
                            .select_music_state
                            .push_smx_pad_profile_event(SmxPadProfileEvent::Applied {
                                pad,
                                preset: false,
                                name,
                            });
                    }
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::CaptureSmxPadConfig {
                        pad,
                        name,
                        set_default,
                        overwrite,
                    },
                ) => {
                    if crate::smx_config::capture_smx_pad_config(pad, &name, set_default) {
                        self.state
                            .screens
                            .select_music_state
                            .push_smx_pad_profile_event(SmxPadProfileEvent::Captured {
                                pad,
                                name,
                                overwrite,
                            });
                    }
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::RenameSmxPadConfig {
                        serial,
                        old_name,
                        new_name,
                        set_default,
                    },
                ) => {
                    profile::rename_pad_config(&old_name, &new_name);
                    if set_default {
                        profile::set_default_pad_config(&serial, &new_name);
                    }
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::SetSmxPadConfigDefault { serial, name },
                ) => {
                    profile::set_default_pad_config(&serial, &name);
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::DeleteSmxPadConfig { name },
                ) => {
                    profile::delete_pad_config(&name);
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::SetSmxPlayerLights(colors),
                ) => {
                    deadsync_smx::set_player_lights(colors);
                    Vec::new()
                }
                RuntimeRequest::Hardware(
                    HardwareRequest::ReenableSmxAutoLights,
                ) => {
                    deadsync_smx::reenable_auto_lights();
                    Vec::new()
                }
                RuntimeRequest::Platform(request) => {
                    execute_platform_request(&self.dirs, request);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::Reinitialize) => {
                    deadsync_online::runtime::init();
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::Lobby(request)) => {
                    match request {
                        LobbyRequest::Search => {
                            deadsync_online::lobbies::runtime_search_lobbies_default();
                        }
                        LobbyRequest::Create { password } => {
                            deadsync_online::lobbies::runtime_create_lobby_with_password_default(
                                &password,
                            );
                        }
                        LobbyRequest::Join { code, password } => {
                            deadsync_online::lobbies::runtime_join_lobby_with_password_default(
                                &code, &password,
                            );
                        }
                        LobbyRequest::Leave => {
                            deadsync_online::lobbies::runtime_leave_lobby_default();
                        }
                        LobbyRequest::SelectSong(song) => {
                            deadsync_online::lobbies::runtime_select_song_default(song);
                        }
                        LobbyRequest::UpdateMachineState { screen_name, ready } => {
                            deadsync_online::lobbies::runtime_update_machine_state_default(
                                screen_name,
                                ready,
                            );
                        }
                        LobbyRequest::UpdateMachineStats {
                            screen_name,
                            p1_ready,
                            p2_ready,
                            p1_stats,
                            p2_stats,
                        } => {
                            deadsync_online::lobbies::runtime_update_machine_state_sides_with_stats_default(
                                screen_name,
                                p1_ready,
                                p2_ready,
                                p1_stats,
                                p2_stats,
                            );
                        }
                        LobbyRequest::Disconnect => {
                            deadsync_online::lobbies::runtime_disconnect();
                        }
                    }
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::StartQrLogin(
                    request,
                )) => {
                    self.qr_login.start(request);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::CancelQrLogin(
                    service,
                )) => {
                    self.qr_login.cancel(service);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::StartScoreImport(
                    request,
                )) => {
                    self.score_import.start(request);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::CancelScoreImport) => {
                    self.score_import.cancel();
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::RefreshPlayerLeaderboard {
                        chart_hash,
                        side,
                        max_entries,
                    },
                ) => {
                    let _ = scores::refresh_player_leaderboards_for_side(
                        &chart_hash,
                        side,
                        max_entries,
                    );
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::LoadMachineReplays {
                    chart_hash,
                    max_entries,
                }) => {
                    let entries = scores::get_machine_replays_local(&chart_hash, max_entries);
                    if self.state.screens.current_screen == CurrentScreen::SelectMusic {
                        self.state
                            .screens
                            .select_music_state
                            .sync_machine_replays(entries);
                    }
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::RefreshSrpgShop {
                    side,
                }) => {
                    let profile = deadsync_profile::runtime_profile_for_side(side);
                    let password = profile.groovestats_password.expose().to_owned();
                    deadsync_online::srpg_shop::runtime_refresh(
                        profile.groovestats_username,
                        password,
                    );
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::DownloadSrpgShopUnlock { shop_id, name, url },
                ) => {
                    let folder = deadsync_config::runtime::get().srpg_shop_folder;
                    let pack_name = deadsync_online::srpg_shop::download_folder(shop_id, folder);
                    deadsync_online::runtime::forget_cached_unlock(&url, pack_name);
                    deadsync_online::runtime::queue_event_unlock_download(&url, &name, pack_name);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::RetryUnlockDownloads) => {
                    let _ = deadsync_online::runtime::retry_failed_unlock_downloads();
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::EnsureStepManiaOnlineCatalog,
                ) => {
                    deadsync_online::stepmaniaonline::runtime_ensure_catalog();
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::RefreshStepManiaOnlineCatalog,
                ) => {
                    deadsync_online::stepmaniaonline::runtime_refresh_catalog();
                    deadsync_online::smo_details::runtime_refresh_details();
                    deadsync_online::smo_describe::runtime_refresh();
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::LoadMoreStepManiaOnlinePacks,
                ) => {
                    // On the beginner tab the next helping is more pack pages
                    // to read, not more catalogue rows to fetch -- and never a
                    // details page, even when there is nothing to walk yet.
                    let state = &self.state.screens.content_browser_state;
                    if state.beginner_showing() {
                        // An empty candidate list would end the walk at once
                        // as "exhausted", and it would never be tried again.
                        let candidates = state.beginner_candidates();
                        if !candidates.is_empty() {
                            deadsync_online::beginner::runtime_find_more(
                                &candidates,
                                &self.dirs.beginner_verdict_cache_file(),
                            );
                        }
                    } else {
                        deadsync_online::smo_details::runtime_load_more();
                    }
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::DownloadStepManiaOnlinePack { pack_id },
                ) => {
                    if let Err(error) = deadsync_online::stepmaniaonline::runtime_queue_download(
                        pack_id,
                        self.dirs.songs_dir(),
                    ) {
                        warn!("Could not queue StepManiaOnline pack {pack_id}: {error}");
                    }
                    Vec::new()
                }
                RuntimeRequest::Online(
                    OnlineRequest::PurchaseSrpgShopItem {
                        shop_id,
                        item_id,
                        type_id,
                    },
                ) => {
                    deadsync_online::srpg_shop::runtime_purchase(shop_id, item_id, type_id);
                    Vec::new()
                }
                RuntimeRequest::Online(OnlineRequest::Requestline(request)) => {
                    match request {
                        RequestlineRequest::SetOpen { open } => {
                            self.requestline.set_requests_open(open);
                        }
                        RequestlineRequest::Remove { id } => {
                            self.requestline.remove_request(id);
                        }
                    }
                    Vec::new()
                }
            },
        };
        self.run_commands(commands, event_loop);
        Ok(())
    }

    pub(super) fn link_online_profile(
        &mut self,
        target: CurrentScreen,
        profile_id: String,
        display_name: String,
    ) {
        match target {
            CurrentScreen::ArrowCloudLogin => {
                let color_index = self.state.screens.menu_state.color_index();
                self.state
                    .screens
                    .arrowcloud_login_state
                    .set_color_index(color_index);
                self.state
                    .screens
                    .arrowcloud_login_state
                    .set_target_profile(Some(QrLoginProfileTarget {
                        id: profile_id,
                        display_name,
                    }));
            }
            CurrentScreen::GrooveStatsLogin => {
                let color_index = self.state.screens.menu_state.color_index();
                self.state
                    .screens
                    .groovestats_login_state
                    .set_color_index(color_index);
                self.state
                    .screens
                    .groovestats_login_state
                    .set_target_profile(Some(QrLoginProfileTarget {
                        id: profile_id,
                        display_name,
                    }));
            }
            _ => {}
        }
        self.handle_navigation_action(target);
    }

    pub(super) fn save_song_offset_changes(
        &mut self,
        changes: &[sync_offset::SongOffsetSyncChange],
    ) -> sync_offset::SongOffsetSaveSummary {
        let summary = sync_offset::save_song_offset_changes(
            changes,
            config::runtime::song_path_is_writable,
            |simfile_path| {
                let updated_song = song_loading::reload_song_in_cache(simfile_path)?;
                let screen_song = self
                    .state
                    .screens
                    .player_options_state
                    .as_mut()
                    .map(crate::player_options::PlayerOptionsState::song_mut);
                let pending_song = self.state.pending_stage.as_mut().map(|stage| &mut stage.song);
                for song in [screen_song, pending_song].into_iter().flatten() {
                    let _ = deadsync_simfile::runtime_cache::replace_song_arc_if_same_simfile(
                        song,
                        &updated_song,
                    );
                }
                Ok(())
            },
        );

        if summary.saved_files > 0 {
            self.state
                .screens
                .select_music_state
                .refresh_from_song_packs(
                    deadsync_simfile::runtime_cache::get_song_cache().clone(),
                );
        }
        for outcome in &summary.outcomes {
            match &outcome.status {
                sync_offset::SongOffsetSaveStatus::Saved => {}
                sync_offset::SongOffsetSaveStatus::SkippedReadOnly => warn!(
                    "Skipped read-only song offset sync change for '{}'.",
                    outcome.simfile_path.display()
                ),
                sync_offset::SongOffsetSaveStatus::WriteFailed(error) => warn!(
                    "Failed song offset write for '{}': {error}",
                    outcome.simfile_path.display()
                ),
                sync_offset::SongOffsetSaveStatus::CacheRefreshFailed(error) => warn!(
                    "Saved song offset change to '{}', but failed to refresh its song cache: {error}",
                    outcome.simfile_path.display()
                ),
            }
        }
        if summary.saved_files == 1 && summary.cache_refresh_failures == 0 {
            if let Some(path) = summary.first_saved_path.as_deref() {
                info!(
                    "Saved song offset sync changes to '{}' (updated {} #OFFSET tags; refreshed song cache).",
                    path.display(),
                    summary.changed_tags_total
                );
            }
        } else {
            info!(
                "Saved pack sync changes to {} simfiles (updated {} #OFFSET tags; refreshed song cache).",
                summary.saved_files, summary.changed_tags_total
            );
        }
        summary
    }

}
