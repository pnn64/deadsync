use super::bindings::*;
use super::bitmask_custom::*;
use super::super::*;
use crate::screens::player_options::row::BitMapping;

pub(in crate::screens::player_options::panes) fn build_advanced_rows(
    return_screen: Screen,
    scorebox_available: bool,
    golf_enabled: bool,
) -> RowMap {
    let pack_info_label = if return_screen == Screen::SelectCourse {
        tr("PlayerOptions", "StepStatisticsCourseBanner")
    } else {
        tr("PlayerOptions", "StepStatisticsPackInfo")
    };
    let mut gameplay_extras_choices = vec![
        tr("PlayerOptions", "GameplayExtrasFlashColumnForMiss").to_string(),
        tr("PlayerOptions", "GameplayExtrasDensityGraphAtTop").to_string(),
        tr("PlayerOptions", "GameplayExtrasColumnCues").to_string(),
        tr("PlayerOptions", "GameplayExtrasMeasureCues").to_string(),
        tr("PlayerOptions", "GameplayExtrasLiveTimingStats").to_string(),
        tr("PlayerOptions", "GameplayExtrasColumnCountdown").to_string(),
    ];
    if scorebox_available {
        gameplay_extras_choices
            .push(tr("PlayerOptions", "GameplayExtrasDisplayScorebox").to_string());
    }
    if golf_enabled {
        gameplay_extras_choices.push(tr("PlayerOptions", "GameplayExtrasGolfScore").to_string());
    }
    let mut gameplay_extras_binding = GAMEPLAY_EXTRAS;
    if !scorebox_available {
        let BitmaskBinding::Generic { writeback, .. } = &mut gameplay_extras_binding;
        writeback.bit_mapping = BitMapping::Explicit(if golf_enabled {
            &[1, 2, 4, 8, 16, 32, 128]
        } else {
            &[1, 2, 4, 8, 16, 32]
        });
    }
    let column_flash_choices = vec![
        tr("PlayerOptions", "ColumnFlashBlueFantastic").to_string(),
        tr("PlayerOptions", "ColumnFlashWhiteFantastic").to_string(),
        tr("PlayerOptions", "ColumnFlashExcellent").to_string(),
        tr("PlayerOptions", "ColumnFlashGreat").to_string(),
        tr("PlayerOptions", "ColumnFlashDecent").to_string(),
        tr("PlayerOptions", "ColumnFlashWayOff").to_string(),
        tr("PlayerOptions", "ColumnFlashMiss").to_string(),
    ];
    let live_timing_stats_choices = vec![
        tr("PlayerOptions", "LiveTimingStatsMean").to_string(),
        tr("PlayerOptions", "LiveTimingStatsMeanAbs").to_string(),
        tr("PlayerOptions", "LiveTimingStatsMax").to_string(),
    ];

    let mut b = RowBuilder::new();
    b.push(Row::cycle(
        RowId::Turn,
        lookup_key("PlayerOptions", "Turn"),
        lookup_key("PlayerOptionsHelp", "TurnHelp"),
        CycleBinding::Index(TURN),
        vec![
            tr("PlayerOptions", "TurnNone").to_string(),
            tr("PlayerOptions", "TurnMirror").to_string(),
            tr("PlayerOptions", "TurnLeft").to_string(),
            tr("PlayerOptions", "TurnRight").to_string(),
            tr("PlayerOptions", "TurnLRMirror").to_string(),
            tr("PlayerOptions", "TurnUDMirror").to_string(),
            tr("PlayerOptions", "TurnShuffle").to_string(),
            tr("PlayerOptions", "TurnBlender").to_string(),
            tr("PlayerOptions", "TurnRandom").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::Scroll,
        lookup_key("PlayerOptions", "Scroll"),
        lookup_key("PlayerOptionsHelp", "ScrollHelp"),
        SCROLL,
        vec![
            tr("PlayerOptions", "ScrollReverse").to_string(),
            tr("PlayerOptions", "ScrollSplit").to_string(),
            tr("PlayerOptions", "ScrollAlternate").to_string(),
            tr("PlayerOptions", "ScrollCross").to_string(),
            tr("PlayerOptions", "ScrollCentered").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::Hide,
        lookup_key("PlayerOptions", "Hide"),
        lookup_key("PlayerOptionsHelp", "HideHelp"),
        HIDE,
        vec![
            tr("PlayerOptions", "HideTargets").to_string(),
            tr("PlayerOptions", "HideBackground").to_string(),
            tr("PlayerOptions", "HideCombo").to_string(),
            tr("PlayerOptions", "HideLife").to_string(),
            tr("PlayerOptions", "HideScore").to_string(),
            tr("PlayerOptions", "HideDanger").to_string(),
            tr("PlayerOptions", "HideComboExplosions").to_string(),
            tr("PlayerOptions", "HideUsername").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::LifeMeterType,
        lookup_key("PlayerOptions", "LifeMeterType"),
        lookup_key("PlayerOptionsHelp", "LifeMeterTypeHelp"),
        CycleBinding::Index(LIFE_METER_TYPE),
        vec![
            tr("PlayerOptions", "LifeMeterTypeStandard").to_string(),
            tr("PlayerOptions", "LifeMeterTypeSurround").to_string(),
            tr("PlayerOptions", "LifeMeterTypeVertical").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::LifeBarOptions,
        lookup_key("PlayerOptions", "LifeBarOptions"),
        lookup_key("PlayerOptionsHelp", "LifeBarOptionsHelp"),
        LIFE_BAR_OPTIONS,
        vec![
            tr("PlayerOptions", "LifeBarOptionsRainbowMax").to_string(),
            tr("PlayerOptions", "LifeBarOptionsResponsiveColors").to_string(),
            tr("PlayerOptions", "LifeBarOptionsShowLifePercentage").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::DataVisualizations,
        lookup_key("PlayerOptions", "StepStatistics"),
        lookup_key("PlayerOptionsHelp", "StepStatisticsHelp"),
        STEP_STATISTICS,
        vec![
            tr("PlayerOptions", "StepStatisticsDensity").to_string(),
            tr("PlayerOptions", "StepStatisticsBanner").to_string(),
            tr("PlayerOptions", "StepStatisticsJudgements").to_string(),
            tr("PlayerOptions", "StepStatisticsDuration").to_string(),
            pack_info_label.to_string(),
            tr("PlayerOptions", "StepStatisticsStepCounts").to_string(),
            tr("PlayerOptions", "StepStatisticsPeakNps").to_string(),
        ],
    ));
    b.push(Row::custom(
        RowId::StepStatsExtra,
        lookup_key("PlayerOptions", "StepStatsExtra"),
        lookup_key("PlayerOptionsHelp", "StepStatsExtraHelp"),
        STEP_STATS_EXTRA,
        crate::step_stats_gifs::option_settings()
            .iter()
            .map(step_stats_extra_label)
            .collect(),
    ));
    b.push(Row::cycle(
        RowId::DensityGraphBackground,
        lookup_key("PlayerOptions", "DensityGraphBackground"),
        lookup_key("PlayerOptionsHelp", "DensityGraphBackgroundHelp"),
        CycleBinding::Bool(DENSITY_GRAPH_BACKGROUND),
        vec![
            tr("PlayerOptions", "DensityGraphBackgroundSolid").to_string(),
            tr("PlayerOptions", "DensityGraphBackgroundTransparent").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::ScoreDisplay,
        lookup_key("PlayerOptions", "ScoreDisplay"),
        lookup_key("PlayerOptionsHelp", "ScoreDisplayHelp"),
        CycleBinding::Index(SCORE_DISPLAY_MODE),
        vec![
            tr("PlayerOptions", "ScoreDisplayNormal").to_string(),
            tr("PlayerOptions", "ScoreDisplayPredictive").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::ScorePosition,
        lookup_key("PlayerOptions", "ScorePosition"),
        lookup_key("PlayerOptionsHelp", "ScorePositionHelp"),
        CycleBinding::Index(SCORE_POSITION),
        vec![
            tr("PlayerOptions", "ScorePositionNormal").to_string(),
            tr("PlayerOptions", "ScorePositionStepStatistics").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::ActionOnMissedTarget,
        lookup_key("PlayerOptions", "TargetScoreMissPolicy"),
        lookup_key("PlayerOptionsHelp", "TargetScoreMissPolicyHelp"),
        CycleBinding::Index(ACTION_ON_MISSED_TARGET),
        vec![
            tr("PlayerOptions", "TargetScoreMissPolicyNothing").to_string(),
            tr("PlayerOptions", "TargetScoreMissPolicyDimMiniIndicator").to_string(),
            tr("PlayerOptions", "TargetScoreMissPolicyFail").to_string(),
            tr("PlayerOptions", "TargetScoreMissPolicyRestartSong").to_string(),
        ],
    ));
    b.push(Row::custom(
        RowId::MiniIndicator,
        lookup_key("PlayerOptions", "MiniIndicator"),
        lookup_key("PlayerOptionsHelp", "MiniIndicatorHelp"),
        MINI_INDICATOR,
        vec![
            tr("PlayerOptions", "MiniIndicatorNone").to_string(),
            tr("PlayerOptions", "MiniIndicatorSubtractiveScoring").to_string(),
            tr("PlayerOptions", "MiniIndicatorPredictiveScoring").to_string(),
            tr("PlayerOptions", "MiniIndicatorPaceScoring").to_string(),
            tr("PlayerOptions", "MiniIndicatorRivalScoring").to_string(),
            tr("PlayerOptions", "MiniIndicatorPacemaker").to_string(),
            tr("PlayerOptions", "MiniIndicatorStreamProg").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::IndicatorScoreType,
        lookup_key("PlayerOptions", "IndicatorScoreType"),
        lookup_key("PlayerOptionsHelp", "IndicatorScoreTypeHelp"),
        CycleBinding::Index(INDICATOR_SCORE_TYPE),
        vec![
            tr("PlayerOptions", "IndicatorScoreTypeITG").to_string(),
            tr("PlayerOptions", "IndicatorScoreTypeEX").to_string(),
            tr("PlayerOptions", "IndicatorScoreTypeHEX").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::MiniIndicatorSubtractiveDisplay,
        lookup_key("PlayerOptions", "MiniIndicatorSubtractiveDisplay"),
        lookup_key("PlayerOptionsHelp", "MiniIndicatorSubtractiveDisplayHelp"),
        CycleBinding::Index(MINI_INDICATOR_SUBTRACTIVE_DISPLAY),
        vec![
            tr("PlayerOptions", "MiniIndicatorSubtractiveDisplayPercent").to_string(),
            tr("PlayerOptions", "MiniIndicatorSubtractiveDisplayPoints").to_string(),
        ],
    ));
    b.push(
        Row::cycle(
            RowId::TargetScore,
            lookup_key("PlayerOptions", "TargetScore"),
            lookup_key("PlayerOptionsHelp", "TargetScoreHelp"),
            CycleBinding::Index(TARGET_SCORE),
            vec![
                tr("PlayerOptions", "TargetScoreCMinus").to_string(),
                tr("PlayerOptions", "TargetScoreC").to_string(),
                tr("PlayerOptions", "TargetScoreCPlus").to_string(),
                tr("PlayerOptions", "TargetScoreBMinus").to_string(),
                tr("PlayerOptions", "TargetScoreB").to_string(),
                tr("PlayerOptions", "TargetScoreBPlus").to_string(),
                tr("PlayerOptions", "TargetScoreAMinus").to_string(),
                tr("PlayerOptions", "TargetScoreA").to_string(),
                tr("PlayerOptions", "TargetScoreAPlus").to_string(),
                tr("PlayerOptions", "TargetScoreSMinus").to_string(),
                tr("PlayerOptions", "TargetScoreS").to_string(),
                tr("PlayerOptions", "TargetScoreSPlus").to_string(),
                tr("PlayerOptions", "TargetScoreStar1").to_string(),
                tr("PlayerOptions", "TargetScoreStar2").to_string(),
                tr("PlayerOptions", "TargetScoreStar3").to_string(),
                tr("PlayerOptions", "TargetScoreStar4").to_string(),
                tr("PlayerOptions", "TargetScoreSpecifiedValue").to_string(),
                tr("PlayerOptions", "TargetScoreMachineBest").to_string(),
                tr("PlayerOptions", "TargetScorePersonalBest").to_string(),
                tr("PlayerOptions", "TargetScoreGhostData").to_string(),
            ],
        )
        .with_initial_choice_index(10), // S by default
    );
    b.push(Row::custom(
        RowId::TargetScorePercent,
        lookup_key("PlayerOptions", "TargetScorePercent"),
        lookup_key("PlayerOptionsHelp", "TargetScorePercentHelp"),
        TARGET_SCORE_PERCENT,
        (0..=100).map(|percent| format!("{percent}%")).collect(),
    ));
    b.push(Row::cycle(
        RowId::MiniIndicatorSize,
        lookup_key("PlayerOptions", "MiniIndicatorSize"),
        lookup_key("PlayerOptionsHelp", "MiniIndicatorSizeHelp"),
        CycleBinding::Index(MINI_INDICATOR_SIZE),
        vec![
            tr("PlayerOptions", "MiniIndicatorSizeDefault").to_string(),
            tr("PlayerOptions", "MiniIndicatorSizeLarge").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::MiniIndicatorColor,
        lookup_key("PlayerOptions", "MiniIndicatorColor"),
        lookup_key("PlayerOptionsHelp", "MiniIndicatorColorHelp"),
        CycleBinding::Index(MINI_INDICATOR_COLOR),
        vec![
            tr("PlayerOptions", "MiniIndicatorColorDefault").to_string(),
            tr("PlayerOptions", "MiniIndicatorColorDetailed").to_string(),
            tr("PlayerOptions", "MiniIndicatorColorCombo").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::MiniIndicatorPosition,
        lookup_key("PlayerOptions", "MiniIndicatorPosition"),
        lookup_key("PlayerOptionsHelp", "MiniIndicatorPositionHelp"),
        CycleBinding::Index(MINI_INDICATOR_POSITION),
        vec![
            tr("PlayerOptions", "MiniIndicatorPositionDefault").to_string(),
            tr("PlayerOptions", "MiniIndicatorPositionUnderUpArrow").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::GameplayExtras,
        lookup_key("PlayerOptions", "GameplayExtras"),
        lookup_key("PlayerOptionsHelp", "GameplayExtrasHelp"),
        gameplay_extras_binding,
        gameplay_extras_choices,
    ));
    b.push(Row::cycle(
        RowId::GolfDisplay,
        lookup_key("PlayerOptions", "GolfDisplay"),
        lookup_key("PlayerOptionsHelp", "GolfDisplayHelp"),
        CycleBinding::Bool(GOLF_DISPLAY),
        vec![
            tr("PlayerOptions", "GolfChartsOnly").to_string(),
            tr("PlayerOptions", "GolfAllCharts").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::GolfStrokeFeedback,
        lookup_key("PlayerOptions", "GolfStrokeFeedback"),
        lookup_key("PlayerOptionsHelp", "GolfStrokeFeedbackHelp"),
        CycleBinding::Bool(GOLF_STROKE_FEEDBACK),
        vec![
            tr("Common", "Off").to_string(),
            tr("Common", "On").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::ColumnFlashJudgments,
        lookup_key("PlayerOptions", "ColumnFlashJudgments"),
        lookup_key("PlayerOptionsHelp", "ColumnFlashJudgmentsHelp"),
        COLUMN_FLASH_JUDGMENTS,
        column_flash_choices,
    ));
    b.push(Row::cycle(
        RowId::ColumnFlashBrightness,
        lookup_key("PlayerOptions", "ColumnFlashBrightness"),
        lookup_key("PlayerOptionsHelp", "ColumnFlashBrightnessHelp"),
        CycleBinding::Index(COLUMN_FLASH_BRIGHTNESS),
        vec![
            tr("PlayerOptions", "ColumnFlashBrightnessNormal").to_string(),
            tr("PlayerOptions", "ColumnFlashBrightnessDimmed").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::ColumnFlashSize,
        lookup_key("PlayerOptions", "ColumnFlashSize"),
        lookup_key("PlayerOptionsHelp", "ColumnFlashSizeHelp"),
        CycleBinding::Index(COLUMN_FLASH_SIZE),
        vec![
            tr("PlayerOptions", "ColumnFlashSizeDefault").to_string(),
            tr("PlayerOptions", "ColumnFlashSizeCompact").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::LiveTimingStats,
        lookup_key("PlayerOptions", "LiveTimingStats"),
        lookup_key("PlayerOptionsHelp", "LiveTimingStatsHelp"),
        LIVE_TIMING_STATS,
        live_timing_stats_choices,
    ));
    b.push(Row::cycle(
        RowId::CrossoverCues,
        lookup_key("PlayerOptions", "CrossoverCues"),
        lookup_key("PlayerOptionsHelp", "CrossoverCuesHelp"),
        CycleBinding::Bool(CROSSOVER_CUES),
        vec![
            tr("PlayerOptions", "CrossoverCuesOff").to_string(),
            tr("PlayerOptions", "CrossoverCuesOn").to_string(),
        ],
    ));
    b.push(Row::custom(
        RowId::CrossoverCueDuration,
        lookup_key("PlayerOptions", "CrossoverCueDuration"),
        lookup_key("PlayerOptionsHelp", "CrossoverCueDurationHelp"),
        CROSSOVER_CUE_DURATION,
        crossover_cue_duration_choices(),
    ));
    b.push(Row::custom(
        RowId::CrossoverCueQuantization,
        lookup_key("PlayerOptions", "CrossoverCueQuantization"),
        lookup_key("PlayerOptionsHelp", "CrossoverCueQuantizationHelp"),
        CROSSOVER_CUE_QUANTIZATION,
        crossover_cue_quantization_choices(),
    ));
    b.push(Row::cycle(
        RowId::CrossoverCueBrackets,
        lookup_key("PlayerOptions", "CrossoverCueBrackets"),
        lookup_key("PlayerOptionsHelp", "CrossoverCueBracketsHelp"),
        CycleBinding::Bool(CROSSOVER_CUE_BRACKETS),
        vec![
            tr("PlayerOptions", "CrossoverCueBracketsOff").to_string(),
            tr("PlayerOptions", "CrossoverCueBracketsOn").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::ComboColors,
        lookup_key("PlayerOptions", "ComboColors"),
        lookup_key("PlayerOptionsHelp", "ComboColorsHelp"),
        CycleBinding::Index(COMBO_COLORS),
        vec![
            tr("PlayerOptions", "ComboColorsGlow").to_string(),
            tr("PlayerOptions", "ComboColorsSolid").to_string(),
            tr("PlayerOptions", "ComboColorsRainbow").to_string(),
            tr("PlayerOptions", "ComboColorsRainbowScroll").to_string(),
            tr("PlayerOptions", "ComboColorsNone").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::ComboColorMode,
        lookup_key("PlayerOptions", "ComboColorMode"),
        lookup_key("PlayerOptionsHelp", "ComboColorModeHelp"),
        CycleBinding::Index(COMBO_COLOR_MODE),
        vec![
            tr("PlayerOptions", "ComboColorModeFullCombo").to_string(),
            tr("PlayerOptions", "ComboColorModeCurrentCombo").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::CarryCombo,
        lookup_key("PlayerOptions", "CarryCombo"),
        lookup_key("PlayerOptionsHelp", "CarryComboHelp"),
        CycleBinding::Bool(CARRY_COMBO),
        vec![
            tr("PlayerOptions", "CarryComboNo").to_string(),
            tr("PlayerOptions", "CarryComboYes").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::JudgmentTilt,
        lookup_key("PlayerOptions", "JudgmentTilt"),
        lookup_key("PlayerOptionsHelp", "JudgmentTiltHelp"),
        CycleBinding::Bool(JUDGMENT_TILT),
        vec![
            tr("PlayerOptions", "JudgmentTiltNo").to_string(),
            tr("PlayerOptions", "JudgmentTiltYes").to_string(),
        ],
    ));
    b.push(Row::custom(
        RowId::JudgmentTiltIntensity,
        lookup_key("PlayerOptions", "JudgmentTiltIntensity"),
        lookup_key("PlayerOptionsHelp", "JudgmentTiltIntensityHelp"),
        JUDGMENT_TILT_INTENSITY,
        tilt_intensity_choices(),
    ));
    b.push(Row::custom(
        RowId::JudgmentTiltMinThreshold,
        lookup_key("PlayerOptions", "JudgmentTiltMinThreshold"),
        lookup_key("PlayerOptionsHelp", "JudgmentTiltMinThresholdHelp"),
        JUDGMENT_TILT_MIN_THRESHOLD,
        tilt_threshold_choices(),
    ));
    b.push(Row::custom(
        RowId::JudgmentTiltMaxThreshold,
        lookup_key("PlayerOptions", "JudgmentTiltMaxThreshold"),
        lookup_key("PlayerOptionsHelp", "JudgmentTiltMaxThresholdHelp"),
        JUDGMENT_TILT_MAX_THRESHOLD,
        tilt_threshold_choices(),
    ));
    b.push(Row::cycle(
        RowId::JudgmentBehindArrows,
        lookup_key("PlayerOptions", "JudgmentBehindArrows"),
        lookup_key("PlayerOptionsHelp", "JudgmentBehindArrowsHelp"),
        CycleBinding::Bool(JUDGMENT_BEHIND_ARROWS),
        vec![
            tr("PlayerOptions", "JudgmentBehindArrowsOff").to_string(),
            tr("PlayerOptions", "JudgmentBehindArrowsOn").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::OffsetIndicator,
        lookup_key("PlayerOptions", "OffsetIndicator"),
        lookup_key("PlayerOptionsHelp", "OffsetIndicatorHelp"),
        CycleBinding::Bool(OFFSET_INDICATOR),
        vec![
            tr("PlayerOptions", "OffsetIndicatorOff").to_string(),
            tr("PlayerOptions", "OffsetIndicatorOn").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::ErrorBar,
        lookup_key("PlayerOptions", "ErrorBar"),
        lookup_key("PlayerOptionsHelp", "ErrorBarHelp"),
        ERROR_BAR,
        vec![
            tr("PlayerOptions", "ErrorBarColorful").to_string(),
            tr("PlayerOptions", "ErrorBarMonochrome").to_string(),
            tr("PlayerOptions", "ErrorBarText").to_string(),
            tr("PlayerOptions", "ErrorBarHighlight").to_string(),
            tr("PlayerOptions", "ErrorBarAverage").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::TextErrorBarMode,
        lookup_key("PlayerOptions", "TextErrorBarMode"),
        lookup_key("PlayerOptionsHelp", "TextErrorBarModeHelp"),
        CycleBinding::Bool(TEXT_ERROR_BAR_MODE),
        vec![
            tr("PlayerOptions", "TextErrorBarModeWindow").to_string(),
            tr("PlayerOptions", "TextErrorBarModeScalable").to_string(),
        ],
    ));
    b.push(Row::custom(
        RowId::TextErrorBarThreshold,
        lookup_key("PlayerOptions", "TextErrorBarThreshold"),
        lookup_key("PlayerOptionsHelp", "TextErrorBarThresholdHelp"),
        TEXT_ERROR_BAR_THRESHOLD,
        text_error_bar_threshold_choices(),
    ));
    b.push(Row::cycle(
        RowId::TextErrorBarPosition,
        lookup_key("PlayerOptions", "TextErrorBarPosition"),
        lookup_key("PlayerOptionsHelp", "TextErrorBarPositionHelp"),
        CycleBinding::Bool(TEXT_ERROR_BAR_POSITION),
        vec![
            tr("PlayerOptions", "TextErrorBarPositionSplit").to_string(),
            tr("PlayerOptions", "TextErrorBarPositionCentered").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::ShortAverageErrorBar,
        lookup_key("PlayerOptions", "ShortAverageErrorBar"),
        lookup_key("PlayerOptionsHelp", "ShortAverageErrorBarHelp"),
        CycleBinding::Bool(SHORT_AVERAGE_ERROR_BAR),
        vec![
            tr("PlayerOptions", "ShortAverageErrorBarOff").to_string(),
            tr("PlayerOptions", "ShortAverageErrorBarOn").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::CenterTick,
        lookup_key("PlayerOptions", "CenterTick"),
        lookup_key("PlayerOptionsHelp", "CenterTickHelp"),
        CycleBinding::Bool(CENTER_TICK),
        vec![
            tr("PlayerOptions", "CenterTickOff").to_string(),
            tr("PlayerOptions", "CenterTickOn").to_string(),
        ],
    ));
    b.push(Row::custom(
        RowId::AverageErrorBarIntensity,
        lookup_key("PlayerOptions", "AverageErrorBarIntensity"),
        lookup_key("PlayerOptionsHelp", "AverageErrorBarIntensityHelp"),
        AVERAGE_ERROR_BAR_INTENSITY,
        average_error_bar_intensity_choices(),
    ));
    b.push(Row::custom(
        RowId::AverageErrorBarInterval,
        lookup_key("PlayerOptions", "AverageErrorBarInterval"),
        lookup_key("PlayerOptionsHelp", "AverageErrorBarIntervalHelp"),
        AVERAGE_ERROR_BAR_INTERVAL,
        average_error_bar_interval_choices(),
    ));
    b.push(Row::cycle(
        RowId::ErrorBarTrim,
        lookup_key("PlayerOptions", "ErrorBarTrim"),
        lookup_key("PlayerOptionsHelp", "ErrorBarTrimHelp"),
        CycleBinding::Index(ERROR_BAR_TRIM),
        vec![
            tr("PlayerOptions", "ErrorBarTrimOff").to_string(),
            tr("PlayerOptions", "ErrorBarTrimFantastic").to_string(),
            tr("PlayerOptions", "ErrorBarTrimExcellent").to_string(),
            tr("PlayerOptions", "ErrorBarTrimGreat").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::ErrorBarOptions,
        lookup_key("PlayerOptions", "ErrorBarOptions"),
        lookup_key("PlayerOptionsHelp", "ErrorBarOptionsHelp"),
        ERROR_BAR_OPTIONS,
        vec![
            tr("PlayerOptions", "ErrorBarOptionsMoveUp").to_string(),
            tr("PlayerOptions", "ErrorBarOptionsMultiTick").to_string(),
        ],
    ));
    b.push(
        Row::numeric(
            RowId::ErrorBarOffsetX,
            lookup_key("PlayerOptions", "ErrorBarOffsetX"),
            lookup_key("PlayerOptionsHelp", "ErrorBarOffsetXHelp"),
            ERROR_BAR_OFFSET_X,
            hud_offset_choices(),
        )
        .with_initial_choice_index(HUD_OFFSET_ZERO_INDEX),
    );
    b.push(
        Row::numeric(
            RowId::ErrorBarOffsetY,
            lookup_key("PlayerOptions", "ErrorBarOffsetY"),
            lookup_key("PlayerOptionsHelp", "ErrorBarOffsetYHelp"),
            ERROR_BAR_OFFSET_Y,
            hud_offset_choices(),
        )
        .with_initial_choice_index(HUD_OFFSET_ZERO_INDEX),
    );
    b.push(Row::cycle(
        RowId::LongErrorBar,
        lookup_key("PlayerOptions", "LongErrorBar"),
        lookup_key("PlayerOptionsHelp", "LongErrorBarHelp"),
        CycleBinding::Bool(LONG_ERROR_BAR),
        vec![
            tr("PlayerOptions", "LongErrorBarOff").to_string(),
            tr("PlayerOptions", "LongErrorBarOn").to_string(),
        ],
    ));
    b.push(Row::custom(
        RowId::LongErrorBarIntensity,
        lookup_key("PlayerOptions", "LongErrorBarIntensity"),
        lookup_key("PlayerOptionsHelp", "LongErrorBarIntensityHelp"),
        LONG_ERROR_BAR_INTENSITY,
        long_error_bar_intensity_choices(),
    ));
    b.push(Row::custom(
        RowId::LongErrorBarThreshold,
        lookup_key("PlayerOptions", "LongErrorBarThreshold"),
        lookup_key("PlayerOptionsHelp", "LongErrorBarThresholdHelp"),
        LONG_ERROR_BAR_THRESHOLD,
        long_error_bar_threshold_choices(),
    ));
    b.push(Row::custom(
        RowId::LongErrorBarMinSamples,
        lookup_key("PlayerOptions", "LongErrorBarMinSamples"),
        lookup_key("PlayerOptionsHelp", "LongErrorBarMinSamplesHelp"),
        LONG_ERROR_BAR_MIN_SAMPLES,
        long_error_bar_min_samples_choices(),
    ));
    b.push(Row::cycle(
        RowId::MeasureCounter,
        lookup_key("PlayerOptions", "MeasureCounter"),
        lookup_key("PlayerOptionsHelp", "MeasureCounterHelp"),
        CycleBinding::Index(MEASURE_COUNTER),
        vec![
            tr("PlayerOptions", "MeasureCounterNone").to_string(),
            tr("PlayerOptions", "MeasureCounter8th").to_string(),
            tr("PlayerOptions", "MeasureCounter12th").to_string(),
            tr("PlayerOptions", "MeasureCounter16th").to_string(),
            tr("PlayerOptions", "MeasureCounter24th").to_string(),
            tr("PlayerOptions", "MeasureCounter32nd").to_string(),
        ],
    ));
    b.push(Row::custom(
        RowId::MeasureCounterLookahead,
        lookup_key("PlayerOptions", "MeasureCounterLookahead"),
        lookup_key("PlayerOptionsHelp", "MeasureCounterLookaheadHelp"),
        MEASURE_COUNTER_LOOKAHEAD,
        vec![
            tr("PlayerOptions", "MeasureCounterLookahead0").to_string(),
            tr("PlayerOptions", "MeasureCounterLookahead1").to_string(),
            tr("PlayerOptions", "MeasureCounterLookahead2").to_string(),
            tr("PlayerOptions", "MeasureCounterLookahead3").to_string(),
            tr("PlayerOptions", "MeasureCounterLookahead4").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::MeasureCounterOptions,
        lookup_key("PlayerOptions", "MeasureCounterOptions"),
        lookup_key("PlayerOptionsHelp", "MeasureCounterOptionsHelp"),
        MEASURE_COUNTER_OPTIONS,
        vec![
            tr("PlayerOptions", "MeasureCounterOptionsMoveLeft").to_string(),
            tr("PlayerOptions", "MeasureCounterOptionsMoveUp").to_string(),
            tr("PlayerOptions", "MeasureCounterOptionsVerticalLookahead").to_string(),
            tr("PlayerOptions", "MeasureCounterOptionsBrokenRunTotal").to_string(),
            tr("PlayerOptions", "MeasureCounterOptionsRunTimer").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::MeasureLines,
        lookup_key("PlayerOptions", "MeasureLines"),
        lookup_key("PlayerOptionsHelp", "MeasureLinesHelp"),
        CycleBinding::Index(MEASURE_LINES),
        vec![
            tr("PlayerOptions", "MeasureLinesOff").to_string(),
            tr("PlayerOptions", "MeasureLinesMeasure").to_string(),
            tr("PlayerOptions", "MeasureLinesQuarter").to_string(),
            tr("PlayerOptions", "MeasureLinesEighth").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::RescoreEarlyHits,
        lookup_key("PlayerOptions", "RescoreEarlyHits"),
        lookup_key("PlayerOptionsHelp", "RescoreEarlyHitsHelp"),
        CycleBinding::Bool(RESCORE_EARLY_HITS),
        vec![
            tr("PlayerOptions", "RescoreEarlyHitsNo").to_string(),
            tr("PlayerOptions", "RescoreEarlyHitsYes").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::EarlyDecentWayOffOptions,
        lookup_key("PlayerOptions", "EarlyDecentWayOffOptions"),
        lookup_key("PlayerOptionsHelp", "EarlyDecentWayOffOptionsHelp"),
        EARLY_DW_OPTIONS,
        vec![
            tr("PlayerOptions", "EarlyDecentWayOffOptionsHideJudgments").to_string(),
            tr(
                "PlayerOptions",
                "EarlyDecentWayOffOptionsHideNoteFieldFlash",
            )
            .to_string(),
            tr("PlayerOptions", "EarlyDecentWayOffOptionsHideColumnFlash").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::ResultsExtras,
        lookup_key("PlayerOptions", "ResultsExtras"),
        lookup_key("PlayerOptionsHelp", "ResultsExtrasHelp"),
        RESULTS_EXTRAS,
        {
            let mut choices = vec![
                tr("PlayerOptions", "ResultsExtrasTrackEarlyJudgments").to_string(),
                tr("PlayerOptions", "ResultsExtrasScaleScatterplot").to_string(),
                tr("PlayerOptions", "ResultsExtrasDimPostFailScatter").to_string(),
            ];
            if golf_enabled {
                choices.push(tr("PlayerOptions", "ResultsExtrasGolf").to_string());
            }
            choices
        },
    ));
    b.push(Row::cycle(
        RowId::ScatterplotMaxWindow,
        lookup_key("PlayerOptions", "ScatterplotMaxWindow"),
        lookup_key("PlayerOptionsHelp", "ScatterplotMaxWindowHelp"),
        CycleBinding::Index(SCATTERPLOT_MAX_WINDOW),
        vec![
            tr("PlayerOptions", "ScatterplotMaxWindowOff").to_string(),
            tr("PlayerOptions", "ScatterplotMaxWindowFantastic").to_string(),
            tr("PlayerOptions", "ScatterplotMaxWindowExcellent").to_string(),
            tr("PlayerOptions", "ScatterplotMaxWindowGreat").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::TimingWindows,
        lookup_key("PlayerOptions", "TimingWindows"),
        lookup_key("PlayerOptionsHelp", "TimingWindowsHelp"),
        CycleBinding::Index(TIMING_WINDOWS),
        vec![
            tr("PlayerOptions", "TimingWindowsNone").to_string(),
            tr("PlayerOptions", "TimingWindowsWayOffs").to_string(),
            tr("PlayerOptions", "TimingWindowsDecentsAndWayOffs").to_string(),
            tr("PlayerOptions", "TimingWindowsFantasticsAndExcellents").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::FAPlusOptions,
        lookup_key("PlayerOptions", "FAPlusOptions"),
        lookup_key("PlayerOptionsHelp", "FAPlusOptionsHelp"),
        FA_PLUS_OPTIONS,
        vec![
            tr("PlayerOptions", "FAPlusOptionsDisplayFAPlusWindow").to_string(),
            tr("PlayerOptions", "FAPlusOptionsDisplayEXScore").to_string(),
            tr("PlayerOptions", "FAPlusOptionsDisplayHEXScore").to_string(),
            tr("PlayerOptions", "FAPlusOptionsDisplayFAPlusPane").to_string(),
        ],
    ));
    b.push(Row::bitmask(
        RowId::FAPlusWindowOptions,
        lookup_key("PlayerOptions", "FAPlusWindowOptions"),
        lookup_key("PlayerOptionsHelp", "FAPlusWindowOptionsHelp"),
        FA_PLUS_WINDOW_OPTIONS,
        vec![
            tr("PlayerOptions", "FAPlusOptions10msBlueWindow").to_string(),
            tr("PlayerOptions", "FAPlusOptions1510msSplit").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::CustomBlueFantasticWindow,
        lookup_key("PlayerOptions", "CustomBlueFantasticWindow"),
        lookup_key("PlayerOptionsHelp", "CustomBlueFantasticWindowHelp"),
        CycleBinding::Bool(CUSTOM_BLUE_FANTASTIC_WINDOW),
        vec![
            tr("PlayerOptions", "CustomBlueFantasticWindowNo").to_string(),
            tr("PlayerOptions", "CustomBlueFantasticWindowYes").to_string(),
        ],
    ));
    b.push(Row::custom(
        RowId::CustomBlueFantasticWindowMs,
        lookup_key("PlayerOptions", "CustomBlueFantasticWindowMs"),
        lookup_key("PlayerOptionsHelp", "CustomBlueFantasticWindowMsHelp"),
        CUSTOM_BLUE_FANTASTIC_WINDOW_MS,
        custom_fantastic_window_choices(),
    ));
    b.push(Row::cycle(
        RowId::SmxFsrDisplay,
        lookup_key("PlayerOptions", "SmxFsrDisplay"),
        lookup_key("PlayerOptionsHelp", "SmxFsrDisplayHelp"),
        CycleBinding::Bool(SMX_FSR_DISPLAY),
        vec![
            tr("Common", "No").to_string(),
            tr("Common", "Yes").to_string(),
        ],
    ));
    b.push(Row::cycle(
        RowId::SmxPadInputDisplay,
        lookup_key("PlayerOptions", "SmxPadInputDisplay"),
        lookup_key("PlayerOptionsHelp", "SmxPadInputDisplayHelp"),
        CycleBinding::Bool(SMX_PAD_INPUT_DISPLAY),
        vec![
            tr("Common", "No").to_string(),
            tr("Common", "Yes").to_string(),
        ],
    ));
    // "What Comes Next" dictates the screen after this one and must always be
    // the last selectable option, just before Exit.
    b.push(
        Row::custom(
            RowId::WhatComesNext,
            lookup_key("PlayerOptions", "WhatComesNext"),
            lookup_key("PlayerOptionsHelp", "WhatComesNextAdvancedHelp"),
            super::super::WHAT_COMES_NEXT,
            what_comes_next_choices(OptionsPane::Advanced, return_screen),
        )
        .with_mirror_across_players(),
    );
    b.push(Row::exit());
    b.finish()
}

