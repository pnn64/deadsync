use crate::screens::player_options::choice;
use crate::screens::player_options::constants::{
    MINI_INDICATOR_COLOR_VARIANTS, MINI_INDICATOR_POSITION_VARIANTS, MINI_INDICATOR_SIZE_VARIANTS,
    MINI_INDICATOR_SUBTRACTIVE_DISPLAY_VARIANTS, SCORE_DISPLAY_MODE_VARIANTS,
    SCORE_POSITION_VARIANTS, TARGET_SCORE_MISS_POLICY_VARIANTS,
};
use crate::screens::player_options::row::{CycleInit, NumericInit, index_binding};
use super::super::*;
use deadsync_profile::{
    ComboColors, ComboMode, ErrorBarTrim, LifeMeterType, MeasureCounter, MeasureLines,
    MiniIndicatorColor, MiniIndicatorPosition, MiniIndicatorScoreType, MiniIndicatorSize,
    MiniIndicatorSubtractiveDisplay, ScatterplotMaxWindow, ScoreDisplayMode, ScorePosition,
    TargetScoreMissPolicy, TargetScoreSetting, TimingWindowsOption, TurnOption,
};

pub(super) const TURN: ChoiceBinding<usize> = index_binding!(
    TURN_OPTION_VARIANTS,
    TurnOption::None,
    turn_option,
    false,
    Some(CycleInit {
        from_profile: |p| {
            TURN_OPTION_VARIANTS
                .iter()
                .position(|&v| v == p.turn_option)
                .unwrap_or(0)
        }
    })
);
pub(super) const LIFE_METER_TYPE: ChoiceBinding<usize> = index_binding!(
    LIFE_METER_TYPE_VARIANTS,
    LifeMeterType::Standard,
    lifemeter_type,
    false,
    Some(CycleInit {
        from_profile: |p| {
            LIFE_METER_TYPE_VARIANTS
                .iter()
                .position(|&v| v == p.lifemeter_type)
                .unwrap_or(0)
        }
    })
);
pub(super) const SCATTERPLOT_MAX_WINDOW: ChoiceBinding<usize> = index_binding!(
    SCATTERPLOT_MAX_WINDOW_VARIANTS,
    ScatterplotMaxWindow::Off,
    scatterplot_max_window,
    false,
    Some(CycleInit {
        from_profile: |p| {
            SCATTERPLOT_MAX_WINDOW_VARIANTS
                .iter()
                .position(|&v| v == p.scatterplot_max_window)
                .unwrap_or(0)
        }
    })
);
pub(super) const SCORE_POSITION: ChoiceBinding<usize> = index_binding!(
    SCORE_POSITION_VARIANTS,
    ScorePosition::Normal,
    score_position,
    false,
    Some(CycleInit {
        from_profile: |p| {
            SCORE_POSITION_VARIANTS
                .iter()
                .position(|&v| v == p.score_position)
                .unwrap_or(0)
        }
    })
);
pub(super) const SCORE_DISPLAY_MODE: ChoiceBinding<usize> = index_binding!(
    SCORE_DISPLAY_MODE_VARIANTS,
    ScoreDisplayMode::Normal,
    score_display_mode,
    false,
    Some(CycleInit {
        from_profile: |p| {
            SCORE_DISPLAY_MODE_VARIANTS
                .iter()
                .position(|&v| v == p.score_display_mode)
                .unwrap_or(0)
        }
    })
);
pub(super) const STEP_STATS_EXTRA: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap) else {
            return Outcome::NONE;
        };
        let Some(setting) = crate::step_stats_gifs::option_settings()
            .get(index)
            .cloned()
        else {
            return Outcome::NONE;
        };
        state.player_options[player_idx].step_stats_extra = setting;
        Outcome::persisted()
    },
};
pub(super) const TARGET_SCORE: ChoiceBinding<usize> = index_binding!(
    TARGET_SCORE_VARIANTS,
    TargetScoreSetting::S,
    target_score,
    true,
    Some(CycleInit {
        from_profile: |p| {
            TARGET_SCORE_VARIANTS
                .iter()
                .position(|&v| v == p.target_score)
                .unwrap_or(0)
        }
    })
);
pub(super) const ACTION_ON_MISSED_TARGET: ChoiceBinding<usize> = index_binding!(
    TARGET_SCORE_MISS_POLICY_VARIANTS,
    TargetScoreMissPolicy::Nothing,
    target_score_miss_policy,
    true,
    Some(CycleInit {
        from_profile: |p| {
            TARGET_SCORE_MISS_POLICY_VARIANTS
                .iter()
                .position(|&v| v == p.target_score_miss_policy)
                .unwrap_or(0)
        }
    })
);
pub(super) const INDICATOR_SCORE_TYPE: ChoiceBinding<usize> = index_binding!(
    MINI_INDICATOR_SCORE_TYPE_VARIANTS,
    MiniIndicatorScoreType::Itg,
    mini_indicator_score_type,
    false,
    Some(CycleInit {
        from_profile: |p| {
            MINI_INDICATOR_SCORE_TYPE_VARIANTS
                .iter()
                .position(|&v| v == p.mini_indicator_score_type)
                .unwrap_or(0)
        }
    })
);
pub(super) const MINI_INDICATOR_SUBTRACTIVE_DISPLAY: ChoiceBinding<usize> = index_binding!(
    MINI_INDICATOR_SUBTRACTIVE_DISPLAY_VARIANTS,
    MiniIndicatorSubtractiveDisplay::Percent,
    mini_indicator_subtractive_display,
    false,
    Some(CycleInit {
        from_profile: |p| {
            MINI_INDICATOR_SUBTRACTIVE_DISPLAY_VARIANTS
                .iter()
                .position(|&v| v == p.mini_indicator_subtractive_display)
                .unwrap_or(0)
        }
    })
);
pub(super) const MINI_INDICATOR_SIZE: ChoiceBinding<usize> = index_binding!(
    MINI_INDICATOR_SIZE_VARIANTS,
    MiniIndicatorSize::Default,
    mini_indicator_size,
    false,
    Some(CycleInit {
        from_profile: |p| {
            MINI_INDICATOR_SIZE_VARIANTS
                .iter()
                .position(|&v| v == p.mini_indicator_size)
                .unwrap_or(0)
        }
    })
);
pub(super) const MINI_INDICATOR_COLOR: ChoiceBinding<usize> = index_binding!(
    MINI_INDICATOR_COLOR_VARIANTS,
    MiniIndicatorColor::Default,
    mini_indicator_color,
    false,
    Some(CycleInit {
        from_profile: |p| {
            MINI_INDICATOR_COLOR_VARIANTS
                .iter()
                .position(|&v| v == p.mini_indicator_color)
                .unwrap_or(0)
        }
    })
);
pub(super) const MINI_INDICATOR_POSITION: ChoiceBinding<usize> = index_binding!(
    MINI_INDICATOR_POSITION_VARIANTS,
    MiniIndicatorPosition::Default,
    mini_indicator_position,
    false,
    Some(CycleInit {
        from_profile: |p| {
            MINI_INDICATOR_POSITION_VARIANTS
                .iter()
                .position(|&v| v == p.mini_indicator_position)
                .unwrap_or(0)
        }
    })
);
pub(super) const COMBO_COLORS: ChoiceBinding<usize> = index_binding!(
    COMBO_COLORS_VARIANTS,
    ComboColors::Glow,
    combo_colors,
    false,
    Some(CycleInit {
        from_profile: |p| {
            COMBO_COLORS_VARIANTS
                .iter()
                .position(|&v| v == p.combo_colors)
                .unwrap_or(0)
        }
    })
);
pub(super) const COMBO_COLOR_MODE: ChoiceBinding<usize> = index_binding!(
    COMBO_MODE_VARIANTS,
    ComboMode::FullCombo,
    combo_mode,
    false,
    Some(CycleInit {
        from_profile: |p| {
            COMBO_MODE_VARIANTS
                .iter()
                .position(|&v| v == p.combo_mode)
                .unwrap_or(0)
        }
    })
);
pub(super) const ERROR_BAR_TRIM: ChoiceBinding<usize> = index_binding!(
    ERROR_BAR_TRIM_VARIANTS,
    ErrorBarTrim::Off,
    error_bar_trim,
    false,
    Some(CycleInit {
        from_profile: |p| {
            ERROR_BAR_TRIM_VARIANTS
                .iter()
                .position(|&v| v == p.error_bar_trim)
                .unwrap_or(0)
        }
    })
);
pub(super) const MEASURE_COUNTER: ChoiceBinding<usize> = index_binding!(
    MEASURE_COUNTER_VARIANTS,
    MeasureCounter::None,
    measure_counter,
    true,
    Some(CycleInit {
        from_profile: |p| {
            MEASURE_COUNTER_VARIANTS
                .iter()
                .position(|&v| v == p.measure_counter)
                .unwrap_or(0)
        }
    })
);
pub(super) const MEASURE_LINES: ChoiceBinding<usize> = index_binding!(
    MEASURE_LINES_VARIANTS,
    MeasureLines::Off,
    measure_lines,
    false,
    Some(CycleInit {
        from_profile: |p| {
            MEASURE_LINES_VARIANTS
                .iter()
                .position(|&v| v == p.measure_lines)
                .unwrap_or(0)
        }
    })
);
pub(super) const TIMING_WINDOWS: ChoiceBinding<usize> = index_binding!(
    TIMING_WINDOWS_VARIANTS,
    TimingWindowsOption::None,
    timing_windows,
    false,
    Some(CycleInit {
        from_profile: |p| {
            TIMING_WINDOWS_VARIANTS
                .iter()
                .position(|&v| v == p.timing_windows)
                .unwrap_or(0)
        }
    })
);

pub(super) const DENSITY_GRAPH_BACKGROUND: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.transparent_density_graph_bg = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| {
            if p.transparent_density_graph_bg { 1 } else { 0 }
        },
    }),
};
pub(super) const GOLF_DISPLAY: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.golf_all_charts = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| usize::from(p.golf_all_charts),
    }),
};
pub(super) const GOLF_STROKE_FEEDBACK: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.golf_stroke_feedback = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| usize::from(p.golf_stroke_feedback),
    }),
};
pub(super) const SMX_FSR_DISPLAY: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.smx_fsr_display = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.smx_fsr_display { 1 } else { 0 },
    }),
};
pub(super) const SMX_PAD_INPUT_DISPLAY: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.smx_pad_input_display = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.smx_pad_input_display { 1 } else { 0 },
    }),
};
pub(super) const CARRY_COMBO: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.carry_combo_between_songs = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| {
            if p.carry_combo_between_songs { 1 } else { 0 }
        },
    }),
};
pub(super) const LONG_ERROR_BAR: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.long_error_bar_enabled = v;
        Outcome::persisted_with_visibility()
    },
    init: Some(CycleInit {
        from_profile: |p| {
            if p.long_error_bar_enabled { 1 } else { 0 }
        },
    }),
};
pub(super) const SHORT_AVERAGE_ERROR_BAR: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.short_average_error_bar_enabled = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| {
            if p.short_average_error_bar_enabled {
                1
            } else {
                0
            }
        },
    }),
};
pub(super) const CENTER_TICK: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.center_tick = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.center_tick { 1 } else { 0 },
    }),
};
pub(super) const TEXT_ERROR_BAR_MODE: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.text_error_bar_scalable = v;
        Outcome::persisted_with_visibility()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.text_error_bar_scalable { 1 } else { 0 },
    }),
};
pub(super) const TEXT_ERROR_BAR_POSITION: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.text_error_bar_centered = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.text_error_bar_centered { 1 } else { 0 },
    }),
};
pub(super) const JUDGMENT_TILT: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.judgment_tilt = v;
        Outcome::persisted_with_visibility()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.judgment_tilt { 1 } else { 0 },
    }),
};
pub(super) const JUDGMENT_BEHIND_ARROWS: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.judgment_back = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.judgment_back { 1 } else { 0 },
    }),
};
pub(super) const OFFSET_INDICATOR: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.error_ms_display = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.error_ms_display { 1 } else { 0 },
    }),
};
pub(super) const RESCORE_EARLY_HITS: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.rescore_early_hits = v;
        Outcome::persisted_with_visibility()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.rescore_early_hits { 1 } else { 0 },
    }),
};
pub(super) const CUSTOM_BLUE_FANTASTIC_WINDOW: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.custom_fantastic_window = v;
        Outcome::persisted_with_visibility()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.custom_fantastic_window { 1 } else { 0 },
    }),
};
pub(super) const CROSSOVER_CUES: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.crossover_cues = v;
        Outcome::persisted_with_visibility()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.crossover_cues { 1 } else { 0 },
    }),
};
pub(super) const CROSSOVER_CUE_BRACKETS: ChoiceBinding<bool> = ChoiceBinding::<bool> {
    apply: |p, v| {
        p.crossover_cue_brackets = v;
        Outcome::persisted()
    },
    init: Some(CycleInit {
        from_profile: |p| if p.crossover_cue_brackets { 1 } else { 0 },
    }),
};

pub(super) const ERROR_BAR_OFFSET_X: NumericBinding = NumericBinding {
    parse: parse_i32,
    apply: |p, v| {
        p.error_bar_offset_x = v;
        Outcome::persisted()
    },
    init: Some(NumericInit {
        from_profile: |p| p.error_bar_offset_x.clamp(HUD_OFFSET_MIN, HUD_OFFSET_MAX),
        format: |v| format!("{v}"),
    }),
};
pub(super) const ERROR_BAR_OFFSET_Y: NumericBinding = NumericBinding {
    parse: parse_i32,
    apply: |p, v| {
        p.error_bar_offset_y = v;
        Outcome::persisted()
    },
    init: Some(NumericInit {
        from_profile: |p| p.error_bar_offset_y.clamp(HUD_OFFSET_MIN, HUD_OFFSET_MAX),
        format: |v| format!("{v}"),
    }),
};

