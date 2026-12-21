use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubRowId {
    TwitchEnabled,
    TwitchChannel,
    TwitchBadges,
    TwitchEmotes,
    TwitchGameplay,
    CheckForUpdates,
    DownloadVideoSupport,
    DownloadWorkshop,
    // Arcade Options
    CoinMode,
    EventMode,
    CoinsPerCredit,
    SongsPerPlay,
    PremiumFree,
    PremiumGrace,
    ContinueOnGiveUp,
    LongSongTime,
    MarathonSongTime,
    // Bookkeeping
    CoinsInserted,
    CreditsSpent,
    PlaysStarted,
    StagesPlayed,
    // System Options
    Game,
    Theme,
    Language,
    LogLevel,
    LogFile,
    DefaultScrollSpeed,
    DefaultScrollDirection,
    DefaultBackgroundFilter,
    DefaultNoteSkin,
    // Graphics Options
    VideoRenderer,
    SoftwareRendererThreads,
    DisplayMode,
    DisplayAspectRatio,
    DisplayResolution,
    RefreshRate,
    FullscreenType,
    PresentMode,
    MaxFps,
    MaxFpsValue,
    FastNoteRendering,
    ShowStats,
    ValidationLayers,
    HighDpi,
    HideMouseCursor,
    VisualDelay,
    OverscanAdjustment,
    AdvancedGraphics,
    // Sound Options
    SoundDevice,
    AudioOutputMode,
    AudioSampleRate,
    MasterVolume,
    SfxVolume,
    AssistTickVolume,
    MusicVolume,
    MineSounds,
    GlobalOffset,
    RateModPreservesPitch,
    ReplayGain,
    ApplyReplayGain,
    #[cfg(target_os = "linux")]
    LinuxAudioBackend,
    #[cfg(target_os = "linux")]
    AlsaExclusive,
    // Input Options (launcher)
    ConfigureMappings,
    TestInput,
    ConfigurePads,
    InputOptions,
    // Input Backend Options
    GamepadBackend,
    #[cfg(target_os = "linux")]
    AxisFix,
    SmxInput,
    UseFsrs,
    DebugFsrDump,
    // StepManiaX config sub-page
    SmxConfig,
    SmxManagesPadConfig,
    SmxPanelLights,
    SmxUnderglowTheme,
    SmxUnderglowGrb,
    SmxDefaultPadConfig,
    SmxSinglePadPlayer,
    SmxDefaultLightBrightness,
    SmxBgPack,
    SmxJudgePack,
    SmxIdleLights,
    SmxAssignPads,
    SmxSwapPads,
    MenuNavigation,
    OptionsNavigation,
    MenuButtons,
    Debounce,
    // Lights Options
    LightsDriver,
    GameplayPadLights,
    LightsSimplifyBass,
    TestLights,
    // Machine Options
    SelectProfile,
    SelectColor,
    PreferredColor,
    SelectStyle,
    PreferredStyle,
    SelectPlayMode,
    PreferredMode,
    Font,
    BarColor,
    EvaluationStyle,
    EvalSummary,
    EasterEggs,
    ChristmasMode,
    NiceSound,
    NameEntry,
    GameoverScreen,
    WriteCurrentScreen,
    MenuMusic,
    VisualStyle,
    ThemeVariant,
    Replays,
    HeartRateMonitors,
    PerPlayerGlobalOffsets,
    PackIniOffsets,
    DefaultSyncOffset,
    KeyboardFeatures,
    VideoBgs,
    RandomBackgroundMode,
    VersionOverlay,
    VersionOverlaySide,
    ShowLocalIp,
    // Gameplay Options
    BgBrightness,
    CenteredP1Notefield,
    NoteScrollClock,
    SongLuaMode,
    AnimatedBanners,
    ZmodRatingBox,
    BpmDecimal,
    BpmPosition,
    DelayedBack,
    AutoScreenshot,
    DefaultJudgmentPalette,
    ManageJudgmentPalettes,
    // Tournament Mode Options
    TournamentMode,
    TournamentScoring,
    TournamentStepStats,
    TournamentEnforceNoCmod,
    // Select Music Options
    ShowBanners,
    ShowVideoBanners,
    ShowBreakdown,
    BreakdownStyle,
    ShowNativeLanguage,
    MusicWheelSpeed,
    MusicWheelStyle,
    DifficultyColors,
    HideInactiveSeries,
    DefaultSort,
    SeriesSource,
    SongSelectBg,
    SwitchProfile,
    ShowCdTitles,
    ShowWheelGrades,
    ShowWheelLamps,
    ItlRank,
    WheelScores,
    WheelScoreType,
    WheelShowFails,
    WheelItlPoints,
    NewPackBadge,
    ShowGolfPars,
    FolderStats,
    ShowPatternInfo,
    StepArtistBox,
    ChartInfo,
    MusicPreviews,
    PreviewMarker,
    LoopMusic,
    PreviewStartsImmediately,
    ShowGameplayTimer,
    ShowStageDisplay,
    ShowGsBox,
    GsBoxPlacement,
    GsBoxEventsFirst,
    // Course Options
    ShowRandomCourses,
    ShowMostPlayed,
    ShowIndividualScores,
    AutosubmitIndividual,
    AutosubmitPostFailPasses,
    // Advanced Options
    DefaultFailType,
    BannerCache,
    CdTitleCache,
    SongParsingThreads,
    CacheSongs,
    FastLoad,
    AllowSongDeletion,
    // GrooveStats Options
    EnableGrooveStats,
    GrooveStatsScoreboxBoards,
    ShowSrpgShop,
    SrpgShopFolder,
    EnableBoogieStats,
    AutoPopulateScores,
    AutoDownloadUnlocks,
    SeparateUnlocksByPlayer,
    GrooveStatsQrLogin,
    // ArrowCloud Options
    EnableArrowCloud,
    ArrowCloudRegularBoards,
    ArrowCloudEventBoards,
    EnableGolf,
    EnableHardTechArena,
    ArrowCloudSubmitFails,
    ArrowCloudResultDialogs,
    ArrowCloudQrLogin,
    RequestlineEnabled,
    RequestlineSide,
    RequestlineStatus,
    RequestlineSound,
    RequestlineSoundTiming,
    RequestlinePopupIcon,
    RequestlinePopupTiming,
    RequestlinePopupCorner,
    // Online Scoring (launcher)
    GsBsOptions,
    ArrowCloudOptions,
    ScoreImport,
    ShareRips,
    // Null-or-Die (launcher)
    NullOrDieOptions,
    SyncPacks,
    // Null-or-Die Settings
    SyncGraph,
    GraphOrientation,
    GraphOrigin,
    SyncConfidence,
    CacheResults,
    PackSyncThreads,
    Fingerprint,
    Window,
    Step,
    MagicOffset,
    KernelTarget,
    KernelType,
    FullSpectrogram,
    // Sync Pack
    SyncPackPack,
    SyncPackStart,
    // Score Import
    ScoreImportEndpoint,
    ScoreImportProfile,
    ScoreImportPack,
    ScoreImportOnlyMissing,
    ScoreImportStart,
    // Folders submenu
    FoldersDataDir,
    FoldersCacheDir,
    FoldersSongs,
    FoldersCourses,
    FoldersProfiles,
    FoldersScreenshots,
    FoldersLogFile,
    FoldersConfigFile,
}

pub struct SubRow {
    pub id: SubRowId,
    pub label: LookupKey,
    pub choices: &'static [Choice],
    pub inline: bool, // whether to lay out choices inline (vs single centered value)
}

/// Shorthand for `Choice::Localized(lookup_key(section, key))` in const arrays.
#[allow(non_snake_case)]
pub(super) const fn localized_choice(section: &'static str, key: &'static str) -> Choice {
    Choice::Localized(lookup_key(section, key))
}

/// Shorthand for `Choice::Literal(s)` in const arrays.
pub(super) const fn literal_choice(s: &'static str) -> Choice {
    Choice::Literal(s)
}

pub(super) fn set_choice_by_id(
    choice_indices: &mut Vec<usize>,
    rows: &[SubRow],
    id: SubRowId,
    idx: usize,
) {
    if let Some(pos) = rows.iter().position(|r| r.id == id)
        && let Some(slot) = choice_indices.get_mut(pos)
    {
        let max_idx = rows[pos].choices.len().saturating_sub(1);
        *slot = idx.min(max_idx);
    }
}

/// Find the positional index of a row by its `SubRowId`.
pub(super) fn row_position(rows: &[SubRow], id: SubRowId) -> Option<usize> {
    rows.iter().position(|r| r.id == id)
}

/// Read the current choice index for a row identified by `SubRowId`.
pub(super) fn get_choice_by_id(choices: &[usize], rows: &[SubRow], id: SubRowId) -> Option<usize> {
    row_position(rows, id).and_then(|pos| choices.get(pos).copied())
}

/// Get a mutable reference to the choice index for a row identified by `SubRowId`.
pub(super) fn get_choice_by_id_mut<'a>(
    choices: &'a mut [usize],
    rows: &[SubRow],
    id: SubRowId,
) -> Option<&'a mut usize> {
    row_position(rows, id).and_then(move |pos| choices.get_mut(pos))
}

pub(super) const fn yes_no_choice_index(enabled: bool) -> usize {
    if enabled { 1 } else { 0 }
}

pub(super) const fn yes_no_from_choice(idx: usize) -> bool {
    idx == 1
}
