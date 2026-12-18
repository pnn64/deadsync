use super::*;
use deadsync_config::requestline::{RequestlineSound, RequestlineVisual};
use deadsync_theme::views::SystemOptionsServiceRow;

pub(super) fn arrowcloud_enabled(state: &State) -> bool {
    get_choice_by_id(
        &state.sub[SubmenuKind::ArrowCloud].choice_indices,
        ARROWCLOUD_OPTIONS_ROWS,
        SubRowId::EnableArrowCloud,
    )
    .is_some_and(yes_no_from_choice)
}

pub(super) fn golf_features_enabled(state: &State) -> bool {
    get_choice_by_id(
        &state.sub[SubmenuKind::ArrowCloud].choice_indices,
        ARROWCLOUD_OPTIONS_ROWS,
        SubRowId::EnableGolf,
    )
    .is_some_and(yes_no_from_choice)
}

/// Returns `true` when the given submenu row should be treated as disabled
/// (non-interactive and visually dimmed). Add new cases here for any row
/// that should be conditionally locked based on runtime state.
pub(super) fn is_submenu_row_disabled(state: &State, kind: SubmenuKind, id: SubRowId) -> bool {
    match (kind, id) {
        (SubmenuKind::Bookkeeping, _) => true,
        (
            SubmenuKind::ArrowCloud,
            SubRowId::RequestlineEnabled
            | SubRowId::RequestlineSide
            | SubRowId::RequestlineStatus
            | SubRowId::RequestlineSound
            | SubRowId::RequestlineSoundTiming
            | SubRowId::RequestlinePopupIcon
            | SubRowId::RequestlinePopupTiming
            | SubRowId::RequestlinePopupCorner,
        ) => !arrowcloud_enabled(state),
        (SubmenuKind::SelectMusic, SubRowId::WheelScoreType) => {
            get_choice_by_id(
                &state.sub[SubmenuKind::SelectMusic].choice_indices,
                SELECT_MUSIC_OPTIONS_ROWS,
                SubRowId::WheelScores,
            ) != Some(2)
        }
        (SubmenuKind::SelectMusic, SubRowId::WheelShowFails | SubRowId::WheelItlPoints) => {
            get_choice_by_id(
                &state.sub[SubmenuKind::SelectMusic].choice_indices,
                SELECT_MUSIC_OPTIONS_ROWS,
                SubRowId::WheelScores,
            ) == Some(0)
        }
        (SubmenuKind::Downloads, SubRowId::CheckForUpdates) => {
            !state.updater_capabilities.app_update
        }
        (SubmenuKind::Downloads, SubRowId::DownloadVideoSupport) => {
            !state.updater_capabilities.ffmpeg_install
        }
        (SubmenuKind::Coin, SubRowId::EventMode) => {
            get_choice_by_id(
                &state.sub[SubmenuKind::Coin].choice_indices,
                COIN_OPTIONS_ROWS,
                SubRowId::CoinMode,
            ) != Some(2)
        }
        (SubmenuKind::Coin, SubRowId::CoinsPerCredit) => {
            get_choice_by_id(
                &state.sub[SubmenuKind::Coin].choice_indices,
                COIN_OPTIONS_ROWS,
                SubRowId::CoinMode,
            ) != Some(1)
        }
        (SubmenuKind::Coin, SubRowId::PremiumFree | SubRowId::PremiumGrace) => {
            let mode = get_choice_by_id(
                &state.sub[SubmenuKind::Coin].choice_indices,
                COIN_OPTIONS_ROWS,
                SubRowId::CoinMode,
            );
            let event = get_choice_by_id(
                &state.sub[SubmenuKind::Coin].choice_indices,
                COIN_OPTIONS_ROWS,
                SubRowId::EventMode,
            )
            .is_some_and(yes_no_from_choice);
            mode == Some(0) || mode == Some(2) && event
        }
        (SubmenuKind::InputBackend, SubRowId::MenuButtons) => {
            let three_key_navigation = get_choice_by_id(
                &state.sub[SubmenuKind::InputBackend].choice_indices,
                INPUT_BACKEND_OPTIONS_ROWS,
                SubRowId::MenuNavigation,
            ) == Some(1);
            !deadsync_input::any_player_has_dedicated_menu_buttons_for_mode(three_key_navigation)
        }
        _ => false,
    }
}

pub(super) const fn submenu_rows(kind: SubmenuKind) -> &'static [SubRow] {
    match kind {
        SubmenuKind::Coin => COIN_OPTIONS_ROWS,
        SubmenuKind::Bookkeeping => BOOKKEEPING_ROWS,
        SubmenuKind::System => SYSTEM_OPTIONS_ROWS,
        SubmenuKind::Graphics | SubmenuKind::GraphicsBasic => GRAPHICS_OPTIONS_ROWS,
        SubmenuKind::Input => INPUT_OPTIONS_ROWS,
        SubmenuKind::InputBackend => INPUT_BACKEND_OPTIONS_ROWS,
        SubmenuKind::SmxConfig => SMX_CONFIG_OPTIONS_ROWS,
        SubmenuKind::Lights => LIGHTS_OPTIONS_ROWS,
        SubmenuKind::OnlineScoring => ONLINE_SCORING_OPTIONS_ROWS,
        SubmenuKind::Streaming => STREAMING_ROWS,
        SubmenuKind::NullOrDie => NULL_OR_DIE_MENU_ROWS,
        SubmenuKind::NullOrDieOptions => NULL_OR_DIE_OPTIONS_ROWS,
        SubmenuKind::SyncPacks => SYNC_PACK_OPTIONS_ROWS,
        SubmenuKind::Machine => MACHINE_OPTIONS_ROWS,
        SubmenuKind::Advanced => ADVANCED_OPTIONS_ROWS,
        SubmenuKind::Course => COURSE_OPTIONS_ROWS,
        SubmenuKind::Gameplay => GAMEPLAY_OPTIONS_ROWS,
        SubmenuKind::Tournament => TOURNAMENT_OPTIONS_ROWS,
        SubmenuKind::Sound => SOUND_OPTIONS_ROWS,
        SubmenuKind::SelectMusic => SELECT_MUSIC_OPTIONS_ROWS,
        SubmenuKind::GrooveStats => GROOVESTATS_OPTIONS_ROWS,
        SubmenuKind::ArrowCloud => ARROWCLOUD_OPTIONS_ROWS,
        SubmenuKind::ScoreImport => SCORE_IMPORT_OPTIONS_ROWS,
        SubmenuKind::Folders => FOLDERS_OPTIONS_ROWS,
        SubmenuKind::Downloads => DOWNLOADS_ROWS,
    }
}

pub(super) const fn submenu_items(kind: SubmenuKind) -> &'static [Item] {
    match kind {
        SubmenuKind::Coin => COIN_OPTIONS_ITEMS,
        SubmenuKind::Bookkeeping => BOOKKEEPING_ITEMS,
        SubmenuKind::System => SYSTEM_OPTIONS_ITEMS,
        SubmenuKind::Graphics | SubmenuKind::GraphicsBasic => GRAPHICS_OPTIONS_ITEMS,
        SubmenuKind::Input => INPUT_OPTIONS_ITEMS,
        SubmenuKind::InputBackend => INPUT_BACKEND_OPTIONS_ITEMS,
        SubmenuKind::SmxConfig => SMX_CONFIG_OPTIONS_ITEMS,
        SubmenuKind::Lights => LIGHTS_OPTIONS_ITEMS,
        SubmenuKind::OnlineScoring => ONLINE_SCORING_OPTIONS_ITEMS,
        SubmenuKind::Streaming => STREAMING_ITEMS,
        SubmenuKind::NullOrDie => NULL_OR_DIE_MENU_ITEMS,
        SubmenuKind::NullOrDieOptions => NULL_OR_DIE_OPTIONS_ITEMS,
        SubmenuKind::SyncPacks => SYNC_PACK_OPTIONS_ITEMS,
        SubmenuKind::Machine => MACHINE_OPTIONS_ITEMS,
        SubmenuKind::Advanced => ADVANCED_OPTIONS_ITEMS,
        SubmenuKind::Course => COURSE_OPTIONS_ITEMS,
        SubmenuKind::Gameplay => GAMEPLAY_OPTIONS_ITEMS,
        SubmenuKind::Tournament => TOURNAMENT_OPTIONS_ITEMS,
        SubmenuKind::Sound => SOUND_OPTIONS_ITEMS,
        SubmenuKind::SelectMusic => SELECT_MUSIC_OPTIONS_ITEMS,
        SubmenuKind::GrooveStats => GROOVESTATS_OPTIONS_ITEMS,
        SubmenuKind::ArrowCloud => ARROWCLOUD_OPTIONS_ITEMS,
        SubmenuKind::ScoreImport => SCORE_IMPORT_OPTIONS_ITEMS,
        SubmenuKind::Folders => FOLDERS_OPTIONS_ITEMS,
        SubmenuKind::Downloads => DOWNLOADS_ITEMS,
    }
}

pub(super) const fn submenu_title(state: &State, kind: SubmenuKind) -> &'static str {
    match kind {
        SubmenuKind::Coin => "ARCADE OPTIONS",
        SubmenuKind::Bookkeeping => "BOOKKEEPING",
        SubmenuKind::System => "SYSTEM OPTIONS",
        SubmenuKind::GraphicsBasic => "GRAPHIC OPTIONS",
        SubmenuKind::Graphics if state.split_graphics => "ADVANCED GRAPHIC OPTIONS",
        SubmenuKind::Graphics => "GRAPHICS OPTIONS",
        SubmenuKind::Input => "INPUT OPTIONS",
        SubmenuKind::InputBackend => "INPUT OPTIONS",
        SubmenuKind::SmxConfig => "STEPMANIAX",
        SubmenuKind::Lights => "LIGHTS OPTIONS",
        SubmenuKind::OnlineScoring => "ONLINE SCORE SERVICES",
        SubmenuKind::Streaming => "STREAMING SERVICES",
        SubmenuKind::NullOrDie => "NULL-OR-DIE OPTIONS",
        SubmenuKind::NullOrDieOptions => "NULL-OR-DIE OPTIONS",
        SubmenuKind::SyncPacks => "SYNC PACKS",
        SubmenuKind::Machine => "MACHINE OPTIONS",
        SubmenuKind::Advanced => "ADVANCED OPTIONS",
        SubmenuKind::Course => "COURSE OPTIONS",
        SubmenuKind::Gameplay => "GAMEPLAY OPTIONS",
        SubmenuKind::Tournament => "TOURNAMENT MODE OPTIONS",
        SubmenuKind::Sound => "SOUND OPTIONS",
        SubmenuKind::SelectMusic => "SELECT MUSIC OPTIONS",
        SubmenuKind::GrooveStats => "GROOVESTATS OPTIONS",
        SubmenuKind::ArrowCloud => "ARROWCLOUD OPTIONS",
        SubmenuKind::ScoreImport => "SCORE IMPORT",
        SubmenuKind::Folders => "FOLDERS",
        SubmenuKind::Downloads => "DOWNLOADS",
    }
}

pub(super) const fn graphics_entry_kind(state: &State) -> SubmenuKind {
    if state.split_graphics {
        SubmenuKind::GraphicsBasic
    } else {
        SubmenuKind::Graphics
    }
}

const fn is_basic_graphics_setting(id: SubRowId) -> bool {
    matches!(
        id,
        SubRowId::DisplayMode | SubRowId::DisplayAspectRatio | SubRowId::DisplayResolution
    )
}

pub(super) fn submenu_visible_row_indices(
    state: &State,
    kind: SubmenuKind,
    rows: &[SubRow],
) -> Vec<usize> {
    match kind {
        SubmenuKind::ArrowCloud => {
            // With Requestline off only its switch shows. Sound timing only
            // matters with a sound, the corner only with a popup.
            let choices = &state.sub[SubmenuKind::ArrowCloud].choice_indices;
            let choice = |id| get_choice_by_id(choices, ARROWCLOUD_OPTIONS_ROWS, id);
            let requestline = choice(SubRowId::RequestlineEnabled).is_some_and(yes_no_from_choice);
            let sound = choice(SubRowId::RequestlineSound)
                .is_some_and(|index| requestline_sound_from_index(index) != RequestlineSound::Off);
            let popup = choice(SubRowId::RequestlinePopupIcon).is_some_and(|index| {
                requestline_popup_icon_from_index(index) != RequestlineVisual::Off
            });
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| match row.id {
                    SubRowId::RequestlineSide
                    | SubRowId::RequestlineStatus
                    | SubRowId::RequestlineSound
                    | SubRowId::RequestlinePopupIcon
                        if !requestline =>
                    {
                        None
                    }
                    SubRowId::RequestlineSoundTiming if !requestline || !sound => None,
                    SubRowId::RequestlinePopupTiming | SubRowId::RequestlinePopupCorner
                        if !requestline || !popup =>
                    {
                        None
                    }
                    _ => Some(idx),
                })
                .collect()
        }
        SubmenuKind::GraphicsBasic => rows
            .iter()
            .enumerate()
            .filter_map(|(idx, row)| {
                (is_basic_graphics_setting(row.id) || row.id == SubRowId::AdvancedGraphics)
                    .then_some(idx)
            })
            .collect(),
        SubmenuKind::Input => {
            let test_input_on_main = state.service_order.contains(&SystemOptionsServiceRow::TestInput);
            let mappings_on_main = state.service_order.contains(&SystemOptionsServiceRow::ConfigureMappings);
            rows.iter()
                .enumerate()
                .filter_map(|(index, row)| match row.id {
                    SubRowId::TestInput if test_input_on_main => None,
                    SubRowId::ConfigureMappings if mappings_on_main => None,
                    _ => Some(index),
                })
                .collect()
        }
        SubmenuKind::Graphics => {
            let show_sw = graphics_show_software_threads(state);
            let show_max_fps = graphics_show_max_fps(state);
            let show_max_fps_value = graphics_show_max_fps_value(state);
            let show_high_dpi = graphics_show_high_dpi(state);
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| {
                    if row.id == SubRowId::AdvancedGraphics
                        || (state.split_graphics && is_basic_graphics_setting(row.id))
                    {
                        None
                    } else if row.id == SubRowId::SoftwareRendererThreads && !show_sw {
                        None
                    } else if row.id == SubRowId::MaxFps && !show_max_fps {
                        None
                    } else if row.id == SubRowId::MaxFpsValue && !show_max_fps_value {
                        None
                    } else if row.id == SubRowId::HighDpi && !show_high_dpi {
                        None
                    } else {
                        Some(idx)
                    }
                })
                .collect()
        }
        SubmenuKind::InputBackend => {
            // The StepManiaX config page and the FSR debug dump only make sense
            // when FSRs are enabled.
            let show_fsr = get_choice_by_id(
                &state.sub[SubmenuKind::InputBackend].choice_indices,
                INPUT_BACKEND_OPTIONS_ROWS,
                SubRowId::UseFsrs,
            )
            .is_some_and(yes_no_from_choice);
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| {
                    if matches!(row.id, SubRowId::DebugFsrDump | SubRowId::SmxConfig) && !show_fsr {
                        None
                    } else {
                        Some(idx)
                    }
                })
                .collect()
        }
        SubmenuKind::GrooveStats => {
            let show_shop = get_choice_by_id(
                &state.sub[SubmenuKind::GrooveStats].choice_indices,
                GROOVESTATS_OPTIONS_ROWS,
                SubRowId::ShowSrpgShop,
            )
            .is_some_and(yes_no_from_choice);
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| {
                    (row.id != SubRowId::SrpgShopFolder || show_shop).then_some(idx)
                })
                .collect()
        }
        SubmenuKind::NullOrDieOptions => {
            let show_graph_origin = get_choice_by_id(
                &state.sub[SubmenuKind::NullOrDieOptions].choice_indices,
                NULL_OR_DIE_OPTIONS_ROWS,
                SubRowId::GraphOrientation,
            )
            .unwrap_or(0)
                == 0;
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| {
                    (row.id != SubRowId::GraphOrigin || show_graph_origin).then_some(idx)
                })
                .collect()
        }
        SubmenuKind::Course => {
            let autosubmit_individual = get_choice_by_id(
                &state.sub[SubmenuKind::Course].choice_indices,
                COURSE_OPTIONS_ROWS,
                SubRowId::AutosubmitIndividual,
            )
            .is_some_and(yes_no_from_choice);
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| {
                    (row.id != SubRowId::AutosubmitPostFailPasses || autosubmit_individual)
                        .then_some(idx)
                })
                .collect()
        }
        SubmenuKind::Advanced => rows.iter().enumerate().map(|(idx, _)| idx).collect(),
        SubmenuKind::SelectMusic => {
            let show_banners = get_choice_by_id(
                &state.sub[SubmenuKind::SelectMusic].choice_indices,
                SELECT_MUSIC_OPTIONS_ROWS,
                SubRowId::ShowBanners,
            )
            .unwrap_or_else(|| yes_no_choice_index(true));
            let show_banners = yes_no_from_choice(show_banners);
            let show_breakdown = get_choice_by_id(
                &state.sub[SubmenuKind::SelectMusic].choice_indices,
                SELECT_MUSIC_OPTIONS_ROWS,
                SubRowId::ShowBreakdown,
            )
            .unwrap_or_else(|| yes_no_choice_index(true));
            let show_breakdown = yes_no_from_choice(show_breakdown);
            let show_previews = get_choice_by_id(
                &state.sub[SubmenuKind::SelectMusic].choice_indices,
                SELECT_MUSIC_OPTIONS_ROWS,
                SubRowId::MusicPreviews,
            )
            .unwrap_or_else(|| yes_no_choice_index(true));
            let show_previews = yes_no_from_choice(show_previews);
            let show_scorebox = get_choice_by_id(
                &state.sub[SubmenuKind::SelectMusic].choice_indices,
                SELECT_MUSIC_OPTIONS_ROWS,
                SubRowId::ShowGsBox,
            )
            .unwrap_or_else(|| yes_no_choice_index(true));
            let show_scorebox = yes_no_from_choice(show_scorebox);
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| {
                    if row.id == SubRowId::ShowGolfPars && !golf_features_enabled(state) {
                        None
                    } else if row.id == SubRowId::ShowVideoBanners && !show_banners {
                        None
                    } else if row.id == SubRowId::BreakdownStyle && !show_breakdown {
                        None
                    } else if row.id == SubRowId::LoopMusic && !show_previews {
                        None
                    } else if row.id == SubRowId::GsBoxPlacement && !show_scorebox {
                        None
                    } else if row.id == SubRowId::GsBoxEventsFirst && !show_scorebox {
                        None
                    } else {
                        Some(idx)
                    }
                })
                .collect()
        }
        SubmenuKind::Machine => {
            let show_preferred_color = get_choice_by_id(
                &state.sub[SubmenuKind::Machine].choice_indices,
                MACHINE_OPTIONS_ROWS,
                SubRowId::SelectColor,
            )
            .unwrap_or(1)
                == 0;
            let show_preferred_style = get_choice_by_id(
                &state.sub[SubmenuKind::Machine].choice_indices,
                MACHINE_OPTIONS_ROWS,
                SubRowId::SelectStyle,
            )
            .unwrap_or(1)
                == 0;
            let show_preferred_mode = get_choice_by_id(
                &state.sub[SubmenuKind::Machine].choice_indices,
                MACHINE_OPTIONS_ROWS,
                SubRowId::SelectPlayMode,
            )
            .unwrap_or(1)
                == 0;
            let show_theme_variant = get_choice_by_id(
                &state.sub[SubmenuKind::Machine].choice_indices,
                MACHINE_OPTIONS_ROWS,
                SubRowId::VisualStyle,
            )
            .is_some_and(|idx| visual_style_from_choice(idx).is_srpg());
            let show_default_sync_offset = get_choice_by_id(
                &state.sub[SubmenuKind::Machine].choice_indices,
                MACHINE_OPTIONS_ROWS,
                SubRowId::PackIniOffsets,
            )
            .is_some_and(yes_no_from_choice);
            let show_random_background_mode = get_choice_by_id(
                &state.sub[SubmenuKind::Machine].choice_indices,
                MACHINE_OPTIONS_ROWS,
                SubRowId::VideoBgs,
            )
            .is_some_and(yes_no_from_choice);
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| {
                    if row.id == SubRowId::ThemeVariant && !show_theme_variant {
                        None
                    } else if row.id == SubRowId::PreferredColor && !show_preferred_color {
                        None
                    } else if row.id == SubRowId::PreferredStyle && !show_preferred_style {
                        None
                    } else if row.id == SubRowId::PreferredMode && !show_preferred_mode {
                        None
                    } else if row.id == SubRowId::DefaultSyncOffset && !show_default_sync_offset {
                        None
                    } else if row.id == SubRowId::RandomBackgroundMode
                        && !show_random_background_mode
                    {
                        None
                    } else {
                        Some(idx)
                    }
                })
                .collect()
        }
        #[cfg(target_os = "linux")]
        SubmenuKind::Sound => {
            let show_apply = sound_replaygain_enabled(state);
            let show_alsa = sound_show_alsa_exclusive(state);
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| {
                    if row.id == SubRowId::AlsaExclusive && !show_alsa {
                        None
                    } else if row.id == SubRowId::ApplyReplayGain && !show_apply {
                        None
                    } else {
                        Some(idx)
                    }
                })
                .collect()
        }
        #[cfg(not(target_os = "linux"))]
        SubmenuKind::Sound => {
            let show_apply = sound_replaygain_enabled(state);
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| {
                    if row.id == SubRowId::ApplyReplayGain && !show_apply {
                        None
                    } else {
                        Some(idx)
                    }
                })
                .collect()
        }
        SubmenuKind::SmxConfig => {
            // Pad-assignment rows depend on how many StepManiaX pads are connected:
            // one pad gets a simple P1/P2 picker; two pads get the assign + swap
            // rows (which can separate same-jumper pads). With none connected, show
            // neither.
            let pad_count = state
                .smx_assignment
                .pads
                .iter()
                .filter(|pad| pad.connected)
                .count();
            let panel_lights = get_choice_by_id(
                &state.sub[SubmenuKind::SmxConfig].choice_indices,
                SMX_CONFIG_OPTIONS_ROWS,
                SubRowId::SmxPanelLights,
            )
            .is_some_and(yes_no_from_choice);
            let underglow_theme = get_choice_by_id(
                &state.sub[SubmenuKind::SmxConfig].choice_indices,
                SMX_CONFIG_OPTIONS_ROWS,
                SubRowId::SmxUnderglowTheme,
            )
            .is_some_and(yes_no_from_choice);
            rows.iter()
                .enumerate()
                .filter_map(|(idx, row)| match row.id {
                    SubRowId::SmxUnderglowGrb if !underglow_theme => None,
                    SubRowId::SmxSinglePadPlayer if pad_count != 1 => None,
                    SubRowId::SmxAssignPads | SubRowId::SmxSwapPads if pad_count != 2 => None,
                    SubRowId::SmxBgPack | SubRowId::SmxJudgePack | SubRowId::SmxIdleLights
                        if !panel_lights =>
                    {
                        None
                    }
                    _ => Some(idx),
                })
                .collect()
        }
        _ => (0..rows.len()).collect(),
    }
}

pub(super) fn cached_submenu_visible_rows(
    state: &State,
    kind: SubmenuKind,
) -> std::cell::Ref<'_, [usize]> {
    if state.submenu_visible_cache_kind.get() != Some(kind) {
        let visible_rows = submenu_visible_row_indices(state, kind, submenu_rows(kind));
        *state.submenu_visible_rows_cache.borrow_mut() = visible_rows;
        state.submenu_visible_cache_kind.set(Some(kind));
    }
    std::cell::Ref::map(state.submenu_visible_rows_cache.borrow(), Vec::as_slice)
}

pub(super) fn take_cached_submenu_visible_rows(state: &mut State, kind: SubmenuKind) -> Vec<usize> {
    if state.submenu_visible_cache_kind.get() != Some(kind) {
        let visible_rows = submenu_visible_row_indices(state, kind, submenu_rows(kind));
        *state.submenu_visible_rows_cache.get_mut() = visible_rows;
        state.submenu_visible_cache_kind.set(Some(kind));
    }
    std::mem::take(state.submenu_visible_rows_cache.get_mut())
}

pub(super) fn restore_cached_submenu_visible_rows(
    state: &mut State,
    kind: SubmenuKind,
    visible_rows: Vec<usize>,
) {
    debug_assert_eq!(state.submenu_visible_cache_kind.get(), Some(kind));
    *state.submenu_visible_rows_cache.get_mut() = visible_rows;
}

pub(super) fn clear_submenu_visible_rows_cache(state: &State) {
    state.submenu_visible_cache_kind.set(None);
    state.submenu_visible_rows_cache.borrow_mut().clear();
}

pub(super) fn submenu_total_rows(state: &State, kind: SubmenuKind) -> usize {
    cached_submenu_visible_rows(state, kind).len() + 1
}

pub(super) fn submenu_visible_row_to_actual(
    state: &State,
    kind: SubmenuKind,
    visible_row_idx: usize,
) -> Option<usize> {
    cached_submenu_visible_rows(state, kind)
        .get(visible_row_idx)
        .copied()
}

pub(super) fn submenu_choice_indices(state: &State, kind: SubmenuKind) -> &[usize] {
    &state.sub[kind].choice_indices
}

pub(super) fn submenu_choice_indices_mut(state: &mut State, kind: SubmenuKind) -> &mut Vec<usize> {
    &mut state.sub[kind].choice_indices
}

pub(super) fn submenu_cursor_indices(state: &State, kind: SubmenuKind) -> &[usize] {
    &state.sub[kind].cursor_indices
}

pub(super) fn submenu_cursor_indices_mut(state: &mut State, kind: SubmenuKind) -> &mut Vec<usize> {
    &mut state.sub[kind].cursor_indices
}

pub(super) fn sync_submenu_cursor_indices(state: &mut State) {
    for s in state.sub.iter_mut() {
        s.cursor_indices.clone_from(&s.choice_indices);
    }
}
