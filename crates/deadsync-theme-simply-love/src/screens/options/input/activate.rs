use super::super::*;
use deadlib_assets::AssetView;

pub(in crate::screens::options) fn activate_current_selection(
    state: &mut State,
    asset_manager: &dyn AssetView,
) -> ThemeEffect {
    match state.view {
        OptionsView::Main => {
            let visible = visible_items(state);
            let total = visible.len();
            if total == 0 {
                return ThemeEffect::None;
            }
            let sel = state.selected.min(total - 1);
            let item = visible[sel];
            state.pending_submenu_parent_kind = None;

            match item.id {
                ItemId::ArcadeOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Coin);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::Bookkeeping => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Bookkeeping);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::SystemOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::System);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::GraphicsOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(graphics_entry_kind(state));
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::InputOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Input);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::InpConfigureMappings => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    return ThemeEffect::Navigate(Screen::Mappings);
                }
                ItemId::InpTestInput => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    return ThemeEffect::Navigate(Screen::Input);
                }
                ItemId::LightsOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Lights);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::MachineOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Machine);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::AdvancedOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Advanced);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::CourseOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Course);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::GameplayOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Gameplay);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::TournamentModeOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Tournament);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::SoundOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Sound);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::SelectMusicOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::SelectMusic);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::OnlineScoreServices => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::OnlineScoring);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::StreamingServices => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Streaming);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::DownloadPacks => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    clear_navigation_holds(state);
                    show_overlay(
                        &mut state.download_packs_overlay,
                        &state.stepmaniaonline_snapshot,
                        &state.song_packs,
                    );
                    queue_online(
                        state,
                        crate::SimplyLoveOnlineRequest::EnsureStepManiaOnlineCatalog,
                    );
                }
                ItemId::NullOrDieOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    refresh_null_or_die_options(state);
                    state.pending_submenu_kind = Some(SubmenuKind::NullOrDie);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::FoldersOptions => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Folders);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::ManageLocalProfiles => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    return ThemeEffect::Navigate(Screen::ManageLocalProfiles);
                }
                ItemId::ReloadSongsCourses => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    return start_reload_songs_and_courses(state);
                }
                ItemId::RollBackVersion => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Updater(
                        crate::SimplyLoveUpdaterRequest::CheckForRollback,
                    ));
                }
                ItemId::Downloads => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    state.pending_submenu_kind = Some(SubmenuKind::Downloads);
                    state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                    state.submenu_fade_t = 0.0;
                }
                ItemId::Credits => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    return ThemeEffect::NavigateNoFade(Screen::Credits);
                }
                ItemId::Exit => {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    return ThemeEffect::Navigate(Screen::Menu);
                }
                _ => {}
            }
            ThemeEffect::None
        }
        OptionsView::Submenu(kind) => {
            let total = submenu_total_rows(state, kind);
            if total == 0 {
                return ThemeEffect::None;
            }
            let selected_row = state.sub_selected.min(total.saturating_sub(1));
            if kind == SubmenuKind::Downloads
                && let Some(row) = submenu_visible_row_to_actual(state, kind, selected_row)
                    .and_then(|index| DOWNLOADS_ROWS.get(index))
            {
                if is_submenu_row_disabled(state, kind, row.id) {
                    return ThemeEffect::None;
                }
                let request = match row.id {
                    SubRowId::CheckForUpdates => crate::SimplyLoveUpdaterRequest::CheckForUpdates,
                    SubRowId::DownloadVideoSupport => {
                        crate::SimplyLoveUpdaterRequest::CheckFfmpegAvailability
                    }
                    SubRowId::DownloadWorkshop => crate::SimplyLoveUpdaterRequest::InstallWorkshop,
                    _ => return ThemeEffect::None,
                };
                queue_sfx(state, "assets/sounds/start.ogg");
                return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Updater(request));
            }
            if matches!(kind, SubmenuKind::SelectMusic)
                && let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row)
            {
                let rows = submenu_rows(kind);
                let row_id = rows.get(row_idx).map(|row| row.id);
                if row_id == Some(SubRowId::ChartInfo) {
                    let choice_idx = submenu_cursor_indices(state, kind)
                        .get(row_idx)
                        .copied()
                        .unwrap_or(0)
                        .min(SELECT_MUSIC_CHART_INFO_NUM_CHOICES.saturating_sub(1));
                    return toggle_select_music_chart_info_option(state, choice_idx);
                }
            }
            if matches!(kind, SubmenuKind::GrooveStats)
                && let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row)
                && submenu_rows(kind).get(row_idx).map(|row| row.id)
                    == Some(SubRowId::GrooveStatsScoreboxBoards)
            {
                let choice_idx = submenu_cursor_indices(state, kind)
                    .get(row_idx)
                    .copied()
                    .unwrap_or(0)
                    .min(GROOVESTATS_SCOREBOX_NUM_CHOICES.saturating_sub(1));
                return toggle_groovestats_scorebox_board(state, choice_idx);
            }
            if matches!(kind, SubmenuKind::Gameplay)
                && let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row)
            {
                let rows = submenu_rows(kind);
                let row_id = rows.get(row_idx).map(|row| row.id);
                if row_id == Some(SubRowId::ManageJudgmentPalettes) {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    show_judgment_palette_overlay(state);
                    return ThemeEffect::None;
                }
                if row_id == Some(SubRowId::AutoScreenshot) {
                    let choice_idx = submenu_cursor_indices(state, kind)
                        .get(row_idx)
                        .copied()
                        .unwrap_or(0)
                        .min(config::theme::AUTO_SS_NUM_FLAGS.saturating_sub(1));
                    return toggle_auto_screenshot_option(state, choice_idx);
                }
            }
            if selected_row == total - 1 {
                queue_sfx(state, "assets/sounds/start.ogg");
                return cancel_current_view(state);
            }
            if kind == SubmenuKind::Streaming
                && submenu_visible_row_to_actual(state, kind, selected_row)
                    .is_some_and(|idx| STREAMING_ROWS[idx].id == SubRowId::TwitchChannel)
            {
                begin_twitch_channel_entry(state);
                return ThemeEffect::None;
            }
            if matches!(kind, SubmenuKind::Input) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(row) = rows.get(row_idx) {
                    match row.id {
                        SubRowId::ConfigureMappings => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            return ThemeEffect::Navigate(Screen::Mappings);
                        }
                        SubRowId::TestInput => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            return ThemeEffect::Navigate(Screen::Input);
                        }
                        SubRowId::ConfigurePads => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            return ThemeEffect::Navigate(Screen::ConfigurePads);
                        }
                        SubRowId::InputOptions => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            state.pending_submenu_kind = Some(SubmenuKind::InputBackend);
                            state.pending_submenu_parent_kind = Some(SubmenuKind::Input);
                            state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                            state.submenu_fade_t = 0.0;
                            return ThemeEffect::None;
                        }
                        _ => {}
                    }
                }
            } else if matches!(kind, SubmenuKind::InputBackend) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(row) = rows.get(row_idx) {
                    match row.id {
                        SubRowId::DebugFsrDump => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            return ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Debug(
                                crate::SimplyLoveDebugRequest::WriteFsrDump,
                            ));
                        }
                        SubRowId::SmxConfig => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            state.pending_submenu_kind = Some(SubmenuKind::SmxConfig);
                            state.pending_submenu_parent_kind = Some(SubmenuKind::InputBackend);
                            state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                            state.submenu_fade_t = 0.0;
                            return ThemeEffect::None;
                        }
                        _ => {}
                    }
                }
            } else if matches!(kind, SubmenuKind::SmxConfig) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(row) = rows.get(row_idx) {
                    match row.id {
                        SubRowId::SmxAssignPads => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            return ThemeEffect::Navigate(Screen::SmxAssignPads);
                        }
                        SubRowId::SmxSwapPads => {
                            // Immediate action: swap P1/P2 and stay on the page so
                            // the user can watch the pad colours swap. Needs both
                            // pads; otherwise it is a no-op, so signal that.
                            if state.smx_assignment.can_swap {
                                queue_sfx(state, "assets/sounds/start.ogg");
                                return ThemeEffect::Runtime(
                                    crate::SimplyLoveRuntimeRequest::Hardware(
                                        crate::SimplyLoveHardwareRequest::SwapSmxPads,
                                    ),
                                );
                            } else {
                                queue_sfx(state, "assets/sounds/common_invalid.ogg");
                            }
                            return ThemeEffect::None;
                        }
                        _ => {}
                    }
                }
            } else if matches!(kind, SubmenuKind::Lights) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(row) = rows.get(row_idx)
                    && row.id == SubRowId::TestLights
                {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    return ThemeEffect::Navigate(Screen::TestLights);
                }
            } else if matches!(kind, SubmenuKind::GraphicsBasic)
                && submenu_visible_row_to_actual(state, kind, selected_row)
                    .is_some_and(|index| GRAPHICS_OPTIONS_ROWS[index].id == SubRowId::AdvancedGraphics)
            {
                queue_sfx(state, "assets/sounds/start.ogg");
                state.pending_submenu_kind = Some(SubmenuKind::Graphics);
                state.pending_submenu_parent_kind = Some(SubmenuKind::GraphicsBasic);
                state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                state.submenu_fade_t = 0.0;
                return ThemeEffect::None;
            } else if matches!(kind, SubmenuKind::Graphics) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(row) = rows.get(row_idx)
                    && row.id == SubRowId::OverscanAdjustment
                {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    return ThemeEffect::Navigate(Screen::OverscanAdjustment);
                }
            } else if matches!(kind, SubmenuKind::Folders) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(request) = rows
                    .get(row_idx)
                    .and_then(|row| folder_reveal_request(&state.app_paths, row.id))
                {
                    return crate::effects::sfx_then(
                        "assets/sounds/start.ogg",
                        ThemeEffect::Runtime(crate::SimplyLoveRuntimeRequest::Platform(request)),
                    );
                }
            } else if matches!(kind, SubmenuKind::OnlineScoring) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(row) = rows.get(row_idx) {
                    match row.id {
                        SubRowId::GsBsOptions => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            state.pending_submenu_kind = Some(SubmenuKind::GrooveStats);
                            state.pending_submenu_parent_kind = Some(SubmenuKind::OnlineScoring);
                            state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                            state.submenu_fade_t = 0.0;
                            return ThemeEffect::None;
                        }
                        SubRowId::ArrowCloudOptions => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            state.pending_submenu_kind = Some(SubmenuKind::ArrowCloud);
                            state.pending_submenu_parent_kind = Some(SubmenuKind::OnlineScoring);
                            state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                            state.submenu_fade_t = 0.0;
                            return ThemeEffect::None;
                        }
                        SubRowId::ScoreImport => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            refresh_score_import_options(state);
                            state.pending_submenu_kind = Some(SubmenuKind::ScoreImport);
                            state.pending_submenu_parent_kind = Some(SubmenuKind::OnlineScoring);
                            state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                            state.submenu_fade_t = 0.0;
                            return ThemeEffect::None;
                        }
                        _ => {}
                    }
                }
            } else if matches!(kind, SubmenuKind::NullOrDie) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(row) = rows.get(row_idx) {
                    match row.id {
                        SubRowId::NullOrDieOptions => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            state.pending_submenu_kind = Some(SubmenuKind::NullOrDieOptions);
                            state.pending_submenu_parent_kind = Some(SubmenuKind::NullOrDie);
                            state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                            state.submenu_fade_t = 0.0;
                            return ThemeEffect::None;
                        }
                        SubRowId::SyncPacks => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            refresh_sync_pack_options(state);
                            state.pending_submenu_kind = Some(SubmenuKind::SyncPacks);
                            state.pending_submenu_parent_kind = Some(SubmenuKind::NullOrDie);
                            state.submenu_transition = SubmenuTransition::FadeOutToSubmenu;
                            state.submenu_fade_t = 0.0;
                            return ThemeEffect::None;
                        }
                        _ => {}
                    }
                }
            } else if matches!(kind, SubmenuKind::ScoreImport) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(row) = rows.get(row_idx) {
                    match row.id {
                        SubRowId::ScoreImportPack => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            refresh_score_import_pack_options(state);
                            open_score_import_pack_picker(state);
                            return ThemeEffect::None;
                        }
                        SubRowId::ScoreImportStart => {
                            queue_sfx(state, "assets/sounds/start.ogg");
                            if let Some(selection) = selected_score_import_selection(state) {
                                if selection.pack_groups.is_empty() {
                                    clear_navigation_holds(state);
                                    state.score_import_confirm =
                                        Some(ScoreImportConfirmState::new(selection));
                                } else {
                                    begin_score_import(state, selection);
                                }
                            } else {
                                deadlib_log::warn!(
                                    "Score import start requested, but no eligible profile is selected."
                                );
                            }
                            return ThemeEffect::None;
                        }
                        _ => {}
                    }
                }
            } else if matches!(kind, SubmenuKind::SyncPacks) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(row) = rows.get(row_idx)
                    && row.id == SubRowId::SyncPackStart
                {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    let selection = selected_sync_pack_selection(state);
                    if selection.pack_group.is_none() {
                        clear_navigation_holds(state);
                        state.sync_pack_confirm = Some(SyncPackConfirmState::new(selection));
                    } else {
                        begin_pack_sync(state, selection);
                    }
                    return ThemeEffect::None;
                }
            } else if matches!(kind, SubmenuKind::Sound) {
                let rows = submenu_rows(kind);
                let Some(row_idx) = submenu_visible_row_to_actual(state, kind, selected_row) else {
                    return ThemeEffect::None;
                };
                if let Some(row) = rows.get(row_idx)
                    && row.id == SubRowId::ApplyReplayGain
                {
                    queue_sfx(state, "assets/sounds/start.ogg");
                    return begin_apply_replaygain(state);
                }
            }
            if dedicated_three_key_nav(state)
                && let Some(action) =
                    apply_submenu_choice_delta(state, asset_manager, 1, NavWrap::Wrap)
            {
                return action;
            }
            ThemeEffect::None
        }
    }
}

