use super::*;
use deadsync_theme::views::SystemOptionsServiceRow;

/// Typed identifier for each top-level Options menu row and submenu item.
/// Used for dispatch so that item selection is string-free.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemId {
    // Top-level Options menu
    ArcadeOptions,
    Bookkeeping,
    SystemOptions,
    GraphicsOptions,
    SoundOptions,
    InputOptions,
    LightsOptions,
    MachineOptions,
    GameplayOptions,
    TournamentModeOptions,
    SelectMusicOptions,
    AdvancedOptions,
    CourseOptions,
    ManageLocalProfiles,
    OnlineScoreServices,
    StreamingServices,
    TwitchEnabled,
    TwitchChannel,
    TwitchBadges,
    TwitchEmotes,
    TwitchGameplay,
    NullOrDieOptions,
    FoldersOptions,
    DownloadPacks,
    ReloadSongsCourses,
    RollBackVersion,
    Downloads,
    Credits,
    Exit,

    // Downloads submenu
    CheckForUpdates,
    DownloadVideoSupport,
    DownloadWorkshop,

    // Arcade Options submenu
    CoinMode,
    CoinEventMode,
    CoinCoinsPerCredit,
    CoinSongsPerPlay,
    CoinPremiumFree,
    CoinPremiumGrace,
    CoinContinueOnGiveUp,
    CoinLongSongTime,
    CoinMarathonSongTime,

    // Bookkeeping submenu
    BookkeepingCoins,
    BookkeepingCredits,
    BookkeepingPlays,
    BookkeepingStages,

    // System Options submenu
    SysGame,
    SysTheme,
    SysLanguage,
    SysLogLevel,
    SysLogFile,
    SysDefaultScrollSpeed,
    SysDefaultScrollDirection,
    SysDefaultBackgroundFilter,
    SysDefaultNoteSkin,

    // Graphics Options submenu
    GfxVideoRenderer,
    GfxSoftwareThreads,
    GfxDisplayMode,
    GfxDisplayAspectRatio,
    GfxDisplayResolution,
    GfxRefreshRate,
    GfxFullscreenType,
    GfxPresentMode,
    GfxMaxFps,
    GfxMaxFpsValue,
    GfxFastNoteRendering,
    GfxShowStats,
    GfxValidationLayers,
    GfxHighDpi,
    GfxHideMouseCursor,
    GfxVisualDelay,
    GfxOverscanAdjustment,
    GfxAdvanced,

    // Input Options submenu (launcher)
    InpConfigureMappings,
    InpTestInput,
    InpConfigurePads,
    InpInputOptions,

    // Input Backend Options submenu
    InpGamepadBackend,
    #[cfg(target_os = "linux")]
    InpAxisFix,
    InpSmxInput,
    InpUseFsrs,
    InpDebugFsrDump,
    // StepManiaX config sub-page
    InpSmxConfig,
    InpSmxManagesPadConfig,
    InpSmxPanelLights,
    InpSmxUnderglowTheme,
    InpSmxUnderglowGrb,
    InpSmxDefaultPadConfig,
    InpSmxSinglePadPlayer,
    InpSmxDefaultLightBrightness,
    InpSmxBgPack,
    InpSmxJudgePack,
    InpSmxIdleLights,
    InpSmxAssignPads,
    InpSmxSwapPads,
    InpMenuNavigation,
    InpOptionsNavigation,
    InpMenuButtons,
    InpDebounce,

    // Lights Options submenu
    LightsDriver,
    LightsGameplayPadLights,
    LightsSimplifyBass,
    LightsTest,

    // Machine Options submenu
    MchSelectProfile,
    MchSelectColor,
    MchPreferredColor,
    MchSelectStyle,
    MchPreferredStyle,
    MchSelectPlayMode,
    MchPreferredMode,
    MchFont,
    MchBarColor,
    MchEvaluationStyle,
    MchEvalSummary,
    MchEasterEggs,
    MchChristmasMode,
    MchNiceSound,
    MchNameEntry,
    MchGameoverScreen,
    MchWriteCurrentScreen,
    MchMenuMusic,
    MchVisualStyle,
    MchThemeVariant,
    MchReplays,
    MchHeartRateMonitors,
    MchPerPlayerGlobalOffsets,
    MchPackIniOffsets,
    MchDefaultSyncOffset,
    MchKeyboardFeatures,
    MchVideoBgs,
    MchRandomBackgroundMode,
    MchVersionOverlay,
    MchVersionOverlaySide,
    MchShowLocalIp,

    // Gameplay Options submenu
    GpBgBrightness,
    GpCenteredP1,
    GpNoteScrollClock,
    GpSongLuaMode,
    GpAnimatedBanners,
    GpZmodRatingBox,
    GpBpmDecimal,
    GpBpmPosition,
    GpDelayedBack,
    GpAutoScreenshot,
    GpDefaultJudgmentPalette,
    GpManageJudgmentPalettes,

    // Tournament Mode Options submenu
    TmEnable,
    TmScoring,
    TmStepStats,
    TmEnforceNoCmod,

    // Sound Options submenu
    SndDevice,
    SndOutputMode,
    #[cfg(target_os = "linux")]
    SndLinuxBackend,
    #[cfg(target_os = "linux")]
    SndAlsaExclusive,
    SndSampleRate,
    SndMasterVolume,
    SndSfxVolume,
    SndAssistTickVolume,
    SndMusicVolume,
    SndMineSounds,
    SndGlobalOffset,
    SndRateModPitch,
    SndReplayGain,
    SndApplyReplayGain,

    // Select Music Options submenu
    SmShowBanners,
    SmShowVideoBanners,
    SmShowBreakdown,
    SmBreakdownStyle,
    SmNativeLanguage,
    SmWheelSpeed,
    SmWheelStyle,
    SmDifficultyColors,
    SmHideInactiveSeries,
    SmDefaultSort,
    SmSeriesSource,
    SmSongSelectBg,
    SmSwitchProfile,
    SmCdTitles,
    SmWheelGrades,
    SmWheelLamps,
    SmWheelItlRank,
    SmWheelScores,
    SmWheelScoreType,
    SmWheelShowFails,
    SmWheelItlPoints,
    SmNewPackBadge,
    SmGolfPars,
    SmFolderStats,
    SmPatternInfo,
    SmStepArtistBox,
    SmChartInfo,
    SmPreviews,
    SmPreviewMarker,
    SmPreviewLoop,
    SmPreviewStartsImmediately,
    SmGameplayTimer,
    SmStageDisplay,
    SmShowRivals,
    SmScoreboxPlacement,
    SmScoreboxEventsFirst,

    // Course Options submenu
    CrsShowRandom,
    CrsShowMostPlayed,
    CrsShowIndividualScores,
    CrsAutosubmitIndividual,
    CrsAutosubmitPostFailPasses,

    // Advanced Options submenu
    AdvDefaultFailType,
    AdvBannerCache,
    AdvCdTitleCache,
    AdvSongParsingThreads,
    AdvCacheSongs,
    AdvFastLoad,
    AdvAllowSongDeletion,

    // GrooveStats Options submenu
    GsEnable,
    GsScoreboxBoards,
    GsShowSrpgShop,
    GsSrpgShopFolder,
    GsEnableBoogie,
    GsAutoPopulate,
    GsAutoDownloadUnlocks,
    GsSeparateUnlocks,
    GsQrLogin,

    // ArrowCloud Options submenu
    AcEnable,
    AcRegularBoards,
    AcEventBoards,
    AcGolf,
    AcHardTechArena,
    AcSubmitFails,
    AcResultDialogs,
    AcQrLogin,
    AcRequestline,
    AcRequestlineSide,
    AcRequestlineStatus,
    AcRequestlineSound,
    AcRequestlineSoundTiming,
    AcRequestlinePopupIcon,
    AcRequestlinePopupTiming,
    AcRequestlinePopupCorner,

    // Online Scoring submenu (launcher)
    OsGsBsOptions,
    OsArrowCloudOptions,
    OsScoreImport,
    OsShareRips,

    // Null-or-Die menu (launcher)
    NodOptions,
    NodSyncPacks,

    // Null-or-Die Settings submenu
    NodSyncGraph,
    NodGraphOrientation,
    NodGraphOrigin,
    NodSyncConfidence,
    NodCacheResults,
    NodPackSyncThreads,
    NodFingerprint,
    NodWindow,
    NodStep,
    NodMagicOffset,
    NodKernelTarget,
    NodKernelType,
    NodFullSpectrogram,

    // Sync Pack submenu
    SpPack,
    SpStart,

    // Score Import submenu
    SiEndpoint,
    SiProfile,
    SiPack,
    SiOnlyMissing,
    SiStart,

    // Folders submenu
    FldDataDir,
    FldCacheDir,
    FldSongs,
    FldCourses,
    FldProfiles,
    FldScreenshots,
    FldLogFile,
    FldConfigFile,
}

/// An entry in the help/description pane for an option item.
#[derive(Clone, Copy)]
pub enum HelpEntry {
    /// Description paragraph text.
    Paragraph(LookupKey),
    /// Bullet point item (rendered with "•" prefix).
    Bullet(LookupKey),
    /// Shell-prepared application path rendered as a paragraph.
    AppPath(AppPathKind),
    /// Shell-prepared live SMX assignment status stored on the Options state.
    SmxAssignmentStatus,
}

/// A simple item model with help text for the description box.
pub struct Item {
    pub id: ItemId,
    pub name: LookupKey,
    pub help: &'static [HelpEntry],
}

#[inline(always)]
pub(super) fn desc_wrap_extra_pad_unscaled() -> f32 {
    // Slightly tighter wrap in 4:3 to avoid edge clipping from font metric/render mismatch.
    widescale(6.0, 0.0)
}

#[inline(always)]
pub(super) fn submenu_inline_widths_fit(widths: &[f32], spacing: f32) -> bool {
    if widths.is_empty() {
        return false;
    }
    if is_wide() {
        return true;
    }
    let total_w = spacing.mul_add(
        widths.len().saturating_sub(1) as f32,
        widths.iter().copied().sum::<f32>(),
    );
    let item_col_w = (list_w_unscaled() - SUB_LABEL_COL_W).max(0.0);
    let inline_w = (item_col_w - SUB_INLINE_ITEMS_LEFT_PAD).max(0.0);
    total_w <= inline_w
}

/// Builds the top-level rows shown for this host/config.
pub(super) fn build_visible_items(
    capabilities: SimplyLoveUpdaterCapabilities,
    service_order: &[SystemOptionsServiceRow],
) -> Vec<&'static Item> {
    let mut items: Vec<_> = ITEMS
        .iter()
        .filter(|item| item_visible(item.id, capabilities))
        .collect();
    if !service_order.is_empty() {
        let priority = |item: &Item| {
            let row = match item.id {
                ItemId::ArcadeOptions => SystemOptionsServiceRow::Arcade,
                ItemId::SystemOptions => SystemOptionsServiceRow::System,
                ItemId::GraphicsOptions => SystemOptionsServiceRow::Graphics,
                ItemId::DownloadPacks => SystemOptionsServiceRow::SongPacks,
                ItemId::Downloads => SystemOptionsServiceRow::Downloads,
                ItemId::InpTestInput => SystemOptionsServiceRow::TestInput,
                ItemId::InpConfigureMappings => SystemOptionsServiceRow::ConfigureMappings,
                ItemId::ReloadSongsCourses => SystemOptionsServiceRow::ReloadSongsCourses,
                _ => return service_order.len(),
            };
            service_order
                .iter()
                .position(|&entry| entry == row)
                .unwrap_or(service_order.len())
        };
        items.extend(INPUT_OPTIONS_ITEMS.iter().filter(|item| priority(item) < service_order.len()));
        // Stable sorting keeps the original order of additional DeadSync rows.
        items.sort_by_key(|item| priority(item));
    }
    items
}

/// Returns the initialization-time list of top-level rows for this host/config.
#[inline(always)]
pub(super) fn visible_items(state: &State) -> &[&'static Item] {
    &state.main_visible_items
}

const fn item_visible(id: ItemId, capabilities: SimplyLoveUpdaterCapabilities) -> bool {
    match id {
        ItemId::RollBackVersion => capabilities.app_update,
        _ => true,
    }
}

pub const ITEMS: &[Item] = &[
    // Top-level ScreenOptionsService rows, ordered to match Simply Love's LineNames.
    Item {
        id: ItemId::SystemOptions,
        name: lookup_key("Options", "SystemOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "SystemOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsSystem", "Game")),
            HelpEntry::Bullet(lookup_key("OptionsSystem", "Theme")),
            HelpEntry::Bullet(lookup_key("OptionsSystem", "Language")),
            HelpEntry::Bullet(lookup_key("OptionsSystem", "LogFile")),
            HelpEntry::Bullet(lookup_key("OptionsSystem", "DefaultNoteSkin")),
        ],
    },
    Item {
        id: ItemId::GraphicsOptions,
        name: lookup_key("Options", "GraphicsOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "GraphicsOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "VideoRenderer")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "DisplayMode")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "DisplayAspectRatio")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "DisplayResolution")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "RefreshRate")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "FullscreenType")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "PresentMode")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "MaxFps")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "FastNoteRendering")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "ShowStats")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "HighDPI")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "HideMouseCursor")),
            HelpEntry::Bullet(lookup_key("OptionsGraphics", "VisualDelay")),
        ],
    },
    Item {
        id: ItemId::SoundOptions,
        name: lookup_key("Options", "SoundOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "SoundOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsSound", "SoundDevice")),
            HelpEntry::Bullet(lookup_key("OptionsSound", "AudioSampleRate")),
            HelpEntry::Bullet(lookup_key("OptionsSound", "MasterVolume")),
            HelpEntry::Bullet(lookup_key("OptionsSound", "SFXVolume")),
            HelpEntry::Bullet(lookup_key("OptionsSound", "AssistTickVolume")),
            HelpEntry::Bullet(lookup_key("OptionsSound", "MusicVolume")),
            HelpEntry::Bullet(lookup_key("OptionsSound", "MineSounds")),
            HelpEntry::Bullet(lookup_key("OptionsSound", "GlobalOffset")),
            HelpEntry::Bullet(lookup_key("OptionsSound", "RateModPreservesPitch")),
            HelpEntry::Bullet(lookup_key("OptionsSound", "ReplayGain")),
        ],
    },
    Item {
        id: ItemId::InputOptions,
        name: lookup_key("Options", "InputOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "InputOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsInput", "ConfigureMappings")),
            HelpEntry::Bullet(lookup_key("OptionsInput", "TestInput")),
            HelpEntry::Bullet(lookup_key("OptionsInput", "InputOptions")),
        ],
    },
    Item {
        id: ItemId::LightsOptions,
        name: lookup_key("Options", "LightsOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "LightsOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsLights", "Driver")),
            HelpEntry::Bullet(lookup_key("OptionsLights", "GameplayPadLights")),
            HelpEntry::Bullet(lookup_key("OptionsLights", "SimplifyBass")),
        ],
    },
    Item {
        id: ItemId::MachineOptions,
        name: lookup_key("Options", "MachineOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "MachineOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "VisualStyle")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "ThemeVariant")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "BarColor")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "SelectProfile")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "SelectColor")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "PreferredColor")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "SelectStyle")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "SelectPlayMode")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "EvalSummary")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "EasterEggs")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "ChristmasMode")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "NiceSound")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "NameEntry")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "GameoverScreen")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "MenuMusic")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "PackIniOffsets")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "KeyboardFeatures")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "VideoBGs")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "RandomMovies")),
            HelpEntry::Bullet(lookup_key("OptionsMachine", "WriteCurrentScreen")),
        ],
    },
    Item {
        id: ItemId::GameplayOptions,
        name: lookup_key("Options", "GameplayOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "GameplayOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsGameplay", "BGBrightness")),
            HelpEntry::Bullet(lookup_key("OptionsGameplay", "CenteredP1Notefield")),
            HelpEntry::Bullet(lookup_key("OptionsGameplay", "NoteScrollClock")),
            HelpEntry::Bullet(lookup_key("OptionsGameplay", "SongLua")),
            HelpEntry::Bullet(lookup_key("OptionsGameplay", "AnimatedBanners")),
            HelpEntry::Bullet(lookup_key("OptionsGameplay", "ZmodRatingBox")),
            HelpEntry::Bullet(lookup_key("OptionsGameplay", "BpmDecimal")),
            HelpEntry::Bullet(lookup_key("OptionsGameplay", "BpmPosition")),
        ],
    },
    Item {
        id: ItemId::TournamentModeOptions,
        name: lookup_key("Options", "TournamentModeOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "TournamentModeOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsTournament", "EnableTournamentMode")),
            HelpEntry::Bullet(lookup_key("OptionsTournament", "ScoringSystem")),
            HelpEntry::Bullet(lookup_key("OptionsTournament", "StepStats")),
            HelpEntry::Bullet(lookup_key("OptionsTournament", "EnforceNoCmod")),
        ],
    },
    Item {
        id: ItemId::SelectMusicOptions,
        name: lookup_key("Options", "SelectMusicOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "SelectMusicOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowBanners")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowVideoBanners")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowBreakdown")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowNativeLanguage")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "MusicWheelSpeed")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "HideInactiveSeries")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "DefaultSort")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "SeriesSource")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "SongSelectBG")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "SwitchProfile")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowCDTitles")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowWheelGrades")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowWheelLamps")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ITLRank")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "NewPackBadge")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowPatternInfo")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "StepArtistBox")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ChartInfo")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "MusicPreviews")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowGameplayTimer")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowStageDisplay")),
            HelpEntry::Bullet(lookup_key("OptionsSelectMusic", "ShowGSBox")),
        ],
    },
    Item {
        id: ItemId::ArcadeOptions,
        name: lookup_key("Options", "ArcadeOptions"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsHelp",
            "ArcadeOptionsHelp",
        ))],
    },
    Item {
        id: ItemId::Bookkeeping,
        name: lookup_key("Options", "Bookkeeping"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsHelp",
            "BookkeepingHelp",
        ))],
    },
    Item {
        id: ItemId::AdvancedOptions,
        name: lookup_key("Options", "AdvancedOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "AdvancedOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsAdvanced", "DefaultFailType")),
            HelpEntry::Bullet(lookup_key("OptionsAdvanced", "BannerCache")),
            HelpEntry::Bullet(lookup_key("OptionsAdvanced", "CDTitleCache")),
            HelpEntry::Bullet(lookup_key("OptionsAdvanced", "SongParsingThreads")),
            HelpEntry::Bullet(lookup_key("OptionsAdvanced", "CacheSongs")),
            HelpEntry::Bullet(lookup_key("OptionsAdvanced", "FastLoad")),
            HelpEntry::Bullet(lookup_key("OptionsAdvanced", "AllowSongDeletion")),
        ],
    },
    Item {
        id: ItemId::CourseOptions,
        name: lookup_key("Options", "CourseOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "CourseOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsCourse", "ShowRandomCourses")),
            HelpEntry::Bullet(lookup_key("OptionsCourse", "ShowMostPlayed")),
            HelpEntry::Bullet(lookup_key("OptionsCourse", "ShowIndividualScores")),
            HelpEntry::Bullet(lookup_key("OptionsCourse", "AutosubmitIndividual")),
            HelpEntry::Bullet(lookup_key("OptionsCourse", "AutosubmitPostFailPasses")),
        ],
    },
    Item {
        id: ItemId::ManageLocalProfiles,
        name: lookup_key("Options", "ManageLocalProfiles"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsHelp",
            "ManageLocalProfilesHelp",
        ))],
    },
    Item {
        id: ItemId::OnlineScoreServices,
        name: lookup_key("Options", "OnlineScoreServices"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "OnlineScoreServicesHelp")),
            HelpEntry::Bullet(lookup_key("OptionsOnlineScoring", "GsBsOptions")),
            HelpEntry::Bullet(lookup_key("OptionsOnlineScoring", "ArrowCloudOptions")),
            HelpEntry::Bullet(lookup_key("OptionsOnlineScoring", "ScoreImport")),
            HelpEntry::Bullet(lookup_key("OptionsOnlineScoring", "ShareRips")),
        ],
    },
    Item {
        id: ItemId::StreamingServices,
        name: lookup_key("Options", "StreamingServices"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsHelp",
            "StreamingServicesHelp",
        ))],
    },
    Item {
        id: ItemId::NullOrDieOptions,
        name: lookup_key("Options", "NullOrDieOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "NullOrDieOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsOnlineScoring", "NullOrDieOptions")),
            HelpEntry::Bullet(lookup_key("OptionsOnlineScoring", "SyncPacks")),
        ],
    },
    Item {
        id: ItemId::FoldersOptions,
        name: lookup_key("Options", "FoldersOptions"),
        help: &[
            HelpEntry::Paragraph(lookup_key("OptionsHelp", "FoldersOptionsHelp")),
            HelpEntry::Bullet(lookup_key("OptionsFolders", "DataDir")),
            HelpEntry::Bullet(lookup_key("OptionsFolders", "CacheDir")),
            HelpEntry::Bullet(lookup_key("OptionsFolders", "Songs")),
            HelpEntry::Bullet(lookup_key("OptionsFolders", "Courses")),
            HelpEntry::Bullet(lookup_key("OptionsFolders", "Profiles")),
            HelpEntry::Bullet(lookup_key("OptionsFolders", "Screenshots")),
            HelpEntry::Bullet(lookup_key("OptionsFolders", "LogFile")),
            HelpEntry::Bullet(lookup_key("OptionsFolders", "ConfigFile")),
        ],
    },
    Item {
        id: ItemId::DownloadPacks,
        name: lookup_key("Options", "DownloadPacks"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsHelp",
            "DownloadPacksHelp",
        ))],
    },
    Item {
        id: ItemId::ReloadSongsCourses,
        name: lookup_key("Options", "ReloadSongsCourses"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsHelp",
            "ReloadSongsCoursesHelp",
        ))],
    },
    Item {
        id: ItemId::RollBackVersion,
        name: lookup_key("Options", "RollBackVersion"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsHelp",
            "RollBackVersionHelp",
        ))],
    },
    Item {
        id: ItemId::Downloads,
        name: lookup_key("Downloads", "Title"),
        help: &[HelpEntry::Paragraph(lookup_key("Downloads", "Help"))],
    },
    Item {
        id: ItemId::Credits,
        name: lookup_key("Options", "Credits"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsHelp",
            "CreditsHelp",
        ))],
    },
    Item {
        id: ItemId::Exit,
        name: lookup_key("Options", "Exit"),
        help: &[HelpEntry::Paragraph(lookup_key("OptionsHelp", "ExitHelp"))],
    },
];
