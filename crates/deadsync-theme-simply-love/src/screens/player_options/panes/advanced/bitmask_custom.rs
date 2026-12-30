use crate::screens::player_options::choice;
use crate::screens::player_options::constants::{
    COLUMN_FLASH_BRIGHTNESS_VARIANTS, COLUMN_FLASH_SIZE_VARIANTS, MINI_INDICATOR_VARIANTS,
};
use crate::screens::player_options::row::{
    BitMapping, BitmaskInit, BitmaskWriteback, CursorInit, CycleInit, fanout_bitmask_binding,
    index_binding,
};
use crate::screens::player_options::state::{
    ColumnFlashMask, EarlyDwMask, ErrorBarOptionsMask, FaPlusMask, GameplayExtrasMask,
    GameplayExtrasMoreMask, HideMask, LifeBarOptionsMask, LiveTimingStatsMask,
    MeasureCounterOptionsMask, PlayerOptionMasks, ResultsExtrasMask, STEP_STATISTICS_ROW_WIDTH,
    ScrollMask, step_statistics_choice_bits, step_statistics_mask_from_choice_bits,
};
use super::super::*;
use deadsync_profile::{
    ColumnFlashBrightness, ColumnFlashSize, ErrorBarMask, MiniIndicator, PlayerOptionsData,
    StepStatsExtra,
};

pub(super) const SCROLL: BitmaskBinding = BitmaskBinding::Generic {
    init: BitmaskInit {
        from_profile: |p| {
            // The Scroll row's choice indices are fixed by build order
            // (0=Reverse, 1=Split, 2=Alternate, 3=Cross, 4=Centered) and the
            // ScrollOption bit positions match. The order assertion in
            // ``scroll_choice_order_matches_scroll_option_bits`` guards the
            // invariant. We translate per-flag rather than copying ``.0`` so
            // any future divergence is caught here.
            use deadsync_profile::ScrollOption;
            let mut bits = ScrollMask::empty();
            if p.scroll_option.contains(ScrollOption::Reverse) {
                bits.insert(ScrollMask::from_bits_retain(1u8 << 0));
            }
            if p.scroll_option.contains(ScrollOption::Split) {
                bits.insert(ScrollMask::from_bits_retain(1u8 << 1));
            }
            if p.scroll_option.contains(ScrollOption::Alternate) {
                bits.insert(ScrollMask::from_bits_retain(1u8 << 2));
            }
            if p.scroll_option.contains(ScrollOption::Cross) {
                bits.insert(ScrollMask::from_bits_retain(1u8 << 3));
            }
            if p.scroll_option.contains(ScrollOption::Centered) {
                bits.insert(ScrollMask::from_bits_retain(1u8 << 4));
            }
            u32::from(bits.bits())
        },
        get_active: |m| u32::from(m.scroll.bits()),
        set_active: |m, b| {
            debug_assert_eq!(
                b & !u32::from(u8::MAX),
                0,
                "ScrollMask init bits exceed u8 width"
            );
            m.scroll = ScrollMask::from_bits_retain(b as u8);
        },
        cursor: CursorInit::FirstActiveBit,
    },
    writeback: BitmaskWriteback {
        project: |_m, p, b| {
            use deadsync_profile::ScrollOption;
            let mask = ScrollMask::from_bits_truncate(b as u8);
            let mut setting = ScrollOption::Normal;
            if mask.contains(ScrollMask::REVERSE) {
                setting = setting.union(ScrollOption::Reverse);
            }
            if mask.contains(ScrollMask::SPLIT) {
                setting = setting.union(ScrollOption::Split);
            }
            if mask.contains(ScrollMask::ALTERNATE) {
                setting = setting.union(ScrollOption::Alternate);
            }
            if mask.contains(ScrollMask::CROSS) {
                setting = setting.union(ScrollOption::Cross);
            }
            if mask.contains(ScrollMask::CENTERED) {
                setting = setting.union(ScrollOption::Centered);
            }
            p.scroll_option = setting;
            p.reverse_scroll = setting.contains(ScrollOption::Reverse);
        },
        bit_mapping: BitMapping::Sequential { width: 5 },
        sync_visibility: false,
    },
};
pub(super) const HIDE: BitmaskBinding = fanout_bitmask_binding!(
    mask = HideMask,
    bits = u8,
    state_field = hide,
    fields = [
        (TARGETS, hide_targets),
        (BACKGROUND, hide_song_bg),
        (COMBO, hide_combo),
        (LIFE, hide_lifebar),
        (SCORE, hide_score),
        (DANGER, hide_danger),
        (COMBO_EXPLOSIONS, hide_combo_explosions),
        (USERNAME, hide_username),
    ],
    sync_visibility = true,
);
pub(super) const LIFE_BAR_OPTIONS: BitmaskBinding = fanout_bitmask_binding!(
    mask = LifeBarOptionsMask,
    bits = u8,
    state_field = life_bar_options,
    fields = [
        (RAINBOW_MAX, rainbow_max),
        (RESPONSIVE_COLORS, responsive_colors),
        (SHOW_LIFE_PERCENT, show_life_percent),
    ],
    sync_visibility = false,
);
pub(super) const STEP_STATISTICS: BitmaskBinding = BitmaskBinding::Generic {
    init: BitmaskInit {
        from_profile: |p| u32::from(step_statistics_choice_bits(p.step_statistics)),
        get_active: |m| u32::from(step_statistics_choice_bits(m.step_statistics)),
        set_active: |m, b| {
            m.step_statistics = step_statistics_mask_from_choice_bits(b);
        },
        cursor: CursorInit::FirstActiveBit,
    },
    writeback: BitmaskWriteback {
        project: |m, p, b| {
            let mask = step_statistics_mask_from_choice_bits(b);
            p.step_statistics = mask;
            m.step_statistics = mask;
        },
        bit_mapping: BitMapping::Sequential {
            width: STEP_STATISTICS_ROW_WIDTH,
        },
        sync_visibility: true,
    },
};
pub(super) const GAMEPLAY_EXTRAS: BitmaskBinding = BitmaskBinding::Generic {
    init: BitmaskInit {
        from_profile: |p| {
            let mut bits = GameplayExtrasMask::empty();
            if p.column_flash_on_miss {
                bits.insert(GameplayExtrasMask::FLASH_COLUMN_FOR_MISS);
            }
            if p.nps_graph_at_top {
                bits.insert(GameplayExtrasMask::DENSITY_GRAPH_AT_TOP);
            }
            if p.column_cues {
                bits.insert(GameplayExtrasMask::COLUMN_CUES);
            }
            if p.measure_cues {
                bits.insert(GameplayExtrasMask::MEASURE_CUES);
            }
            if p.live_timing_stats {
                bits.insert(GameplayExtrasMask::LIVE_TIMING_STATS);
            }
            if p.column_countdown {
                bits.insert(GameplayExtrasMask::COLUMN_COUNTDOWN);
            }
            if p.display_scorebox {
                bits.insert(GameplayExtrasMask::DISPLAY_SCOREBOX);
            }
            if p.show_golf_score {
                bits.insert(GameplayExtrasMask::GOLF_SCORE);
            }
            u32::from(bits.bits())
        },
        get_active: |m| u32::from(m.gameplay_extras.bits()),
        set_active: |m, b| {
            debug_assert_eq!(
                b & !u32::from(u16::MAX),
                0,
                "GameplayExtrasMask init bits exceed u16 width",
            );
            m.gameplay_extras = GameplayExtrasMask::from_bits_retain(b as u16);
        },
        cursor: CursorInit::FirstActiveBit,
    },
    writeback: BitmaskWriteback {
        project: |m, p, b| {
            let mask = GameplayExtrasMask::from_bits_truncate(b as u16);
            p.column_flash_on_miss = mask.contains(GameplayExtrasMask::FLASH_COLUMN_FOR_MISS);
            p.nps_graph_at_top = mask.contains(GameplayExtrasMask::DENSITY_GRAPH_AT_TOP);
            p.column_cues = mask.contains(GameplayExtrasMask::COLUMN_CUES);
            p.measure_cues = mask.contains(GameplayExtrasMask::MEASURE_CUES);
            p.live_timing_stats = mask.contains(GameplayExtrasMask::LIVE_TIMING_STATS);
            p.column_countdown = mask.contains(GameplayExtrasMask::COLUMN_COUNTDOWN);
            p.display_scorebox = mask.contains(GameplayExtrasMask::DISPLAY_SCOREBOX);
            p.show_golf_score = mask.contains(GameplayExtrasMask::GOLF_SCORE);
            let mut more = GameplayExtrasMoreMask::empty();
            if p.column_cues {
                more.insert(GameplayExtrasMoreMask::COLUMN_CUES);
            }
            if p.display_scorebox {
                more.insert(GameplayExtrasMoreMask::DISPLAY_SCOREBOX);
            }
            m.gameplay_extras_more = more;
        },
        bit_mapping: BitMapping::Sequential { width: 8 },
        sync_visibility: true,
    },
};
pub(super) const COLUMN_FLASH_JUDGMENTS: BitmaskBinding = BitmaskBinding::Generic {
    init: BitmaskInit {
        from_profile: |p| u32::from(p.column_flash_mask.bits()),
        get_active: |m| u32::from(m.column_flash.bits()),
        set_active: |m, b| {
            debug_assert_eq!(
                b & !u32::from(u8::MAX),
                0,
                "ColumnFlashMask init bits exceed u8 width",
            );
            m.column_flash = ColumnFlashMask::from_bits_retain(b as u8);
        },
        cursor: CursorInit::FirstActiveBit,
    },
    writeback: BitmaskWriteback {
        project: |m, p, b| {
            let mask = ColumnFlashMask::from_bits_truncate(b as u8);
            p.column_flash_mask = mask;
            m.column_flash = mask;
        },
        bit_mapping: BitMapping::Sequential { width: 7 },
        sync_visibility: false,
    },
};
pub(super) const COLUMN_FLASH_BRIGHTNESS: ChoiceBinding<usize> = index_binding!(
    COLUMN_FLASH_BRIGHTNESS_VARIANTS,
    ColumnFlashBrightness::Normal,
    column_flash_brightness,
    false,
    Some(CycleInit {
        from_profile: |p| {
            COLUMN_FLASH_BRIGHTNESS_VARIANTS
                .iter()
                .position(|&v| v == p.column_flash_brightness)
                .unwrap_or(0)
        }
    })
);
pub(super) const COLUMN_FLASH_SIZE: ChoiceBinding<usize> = index_binding!(
    COLUMN_FLASH_SIZE_VARIANTS,
    ColumnFlashSize::Default,
    column_flash_size,
    false,
    Some(CycleInit {
        from_profile: |p| {
            COLUMN_FLASH_SIZE_VARIANTS
                .iter()
                .position(|&v| v == p.column_flash_size)
                .unwrap_or(0)
        }
    })
);
pub(super) const LIVE_TIMING_STATS: BitmaskBinding = BitmaskBinding::Generic {
    init: BitmaskInit {
        from_profile: |p| u32::from(p.live_timing_stats_mask.bits()),
        get_active: |m| u32::from(m.live_timing_stats.bits()),
        set_active: |m, b| {
            debug_assert_eq!(
                b & !u32::from(u8::MAX),
                0,
                "LiveTimingStatsMask init bits exceed u8 width",
            );
            m.live_timing_stats = LiveTimingStatsMask::from_bits_retain(b as u8);
        },
        cursor: CursorInit::FirstActiveBit,
    },
    writeback: BitmaskWriteback {
        project: |m, p, b| {
            let mask = LiveTimingStatsMask::from_bits_truncate(b as u8);
            p.live_timing_stats_mask = mask;
            m.live_timing_stats = mask;
        },
        bit_mapping: BitMapping::Sequential { width: 3 },
        sync_visibility: false,
    },
};
pub(super) const ERROR_BAR: BitmaskBinding = BitmaskBinding::Generic {
    init: BitmaskInit {
        from_profile: |p| {
            // PlayerOptionsData already stores the desired mask; if it's empty (e.g.
            // legacy profile or unset) fall back to the canonical mapping
            // from the visual style + text-mode pair.
            let mask = if p.error_bar_active_mask.is_empty() {
                deadsync_profile::error_bar_mask_from_style(p.error_bar, p.error_bar_text)
            } else {
                p.error_bar_active_mask
            };
            u32::from(mask.bits())
        },
        get_active: |m| u32::from(m.error_bar.bits()),
        set_active: |m, b| {
            debug_assert_eq!(
                b & !u32::from(u8::MAX),
                0,
                "ErrorBarMask init bits exceed u8 width"
            );
            m.error_bar = ErrorBarMask::from_bits_retain(b as u8);
        },
        cursor: CursorInit::FirstActiveBit,
    },
    writeback: BitmaskWriteback {
        project: |_m, p, b| {
            let mask = ErrorBarMask::from_bits_truncate(b as u8);
            p.error_bar_active_mask = mask;
            p.error_bar = deadsync_profile::error_bar_style_from_mask(mask);
            p.error_bar_text = deadsync_profile::error_bar_text_from_mask(mask);
        },
        bit_mapping: BitMapping::Sequential { width: 5 },
        sync_visibility: true,
    },
};
pub(super) const ERROR_BAR_OPTIONS: BitmaskBinding = fanout_bitmask_binding!(
    mask = ErrorBarOptionsMask,
    bits = u8,
    state_field = error_bar_options,
    fields = [(MOVE_UP, error_bar_up), (MULTI_TICK, error_bar_multi_tick),],
    sync_visibility = false,
);
pub(super) const MEASURE_COUNTER_OPTIONS: BitmaskBinding = fanout_bitmask_binding!(
    mask = MeasureCounterOptionsMask,
    bits = u8,
    state_field = measure_counter_options,
    fields = [
        (MOVE_LEFT, measure_counter_left),
        (MOVE_UP, measure_counter_up),
        (VERTICAL_LOOKAHEAD, measure_counter_vert),
        (BROKEN_RUN_TOTAL, broken_run),
        (RUN_TIMER, run_timer),
    ],
    sync_visibility = false,
);
pub(super) fn fa_plus_bits_from_profile(p: &PlayerOptionsData) -> u32 {
    let mut bits = FaPlusMask::empty();
    if p.show_fa_plus_window {
        bits.insert(FaPlusMask::WINDOW);
    }
    if p.show_ex_score {
        bits.insert(FaPlusMask::EX_SCORE);
    }
    if p.show_hard_ex_score {
        bits.insert(FaPlusMask::HARD_EX_SCORE);
    }
    if p.show_fa_plus_pane {
        bits.insert(FaPlusMask::PANE);
    }
    if p.fa_plus_10ms_blue_window {
        bits.insert(FaPlusMask::BLUE_WINDOW_10MS);
    }
    if p.split_15_10ms {
        bits.insert(FaPlusMask::SPLIT_15_10MS);
    }
    u32::from(bits.bits())
}

/// Project the full FA+ mask onto every fan-out profile field. Both FA+
/// rows share the same projection — they only differ in which slice of
/// `FaPlusMask` they own at toggle time.
pub(super) const fn project_fa_plus(
    _m: &mut PlayerOptionMasks,
    p: &mut PlayerOptionsData,
    _b: u32,
    mask: FaPlusMask,
) {
    p.show_fa_plus_window = mask.contains(FaPlusMask::WINDOW);
    p.show_ex_score = mask.contains(FaPlusMask::EX_SCORE);
    p.show_hard_ex_score = mask.contains(FaPlusMask::HARD_EX_SCORE);
    p.show_fa_plus_pane = mask.contains(FaPlusMask::PANE);
    p.fa_plus_10ms_blue_window = mask.contains(FaPlusMask::BLUE_WINDOW_10MS);
    p.split_15_10ms = mask.contains(FaPlusMask::SPLIT_15_10MS);
}

pub(super) const FA_PLUS_OPTIONS: BitmaskBinding = BitmaskBinding::Generic {
    init: BitmaskInit {
        // FA+ Options owns bits 0..=3 of FaPlusMask (WINDOW/EX/HARD_EX/PANE).
        // The row stores its slice in row-local coordinates: choice i ⇔ bit i.
        from_profile: |p| (fa_plus_bits_from_profile(p)) & 0b0000_1111,
        get_active: |m| u32::from(m.fa_plus.bits() & 0b0000_1111),
        set_active: |m, b| {
            debug_assert_eq!(
                b & !0b0000_1111u32,
                0,
                "FA+ Options bits exceed slice width"
            );
            let preserved = m.fa_plus.bits() & 0b1111_0000;
            m.fa_plus = FaPlusMask::from_bits_retain(preserved | (b as u8 & 0b0000_1111));
        },
        cursor: CursorInit::Fixed(0),
    },
    writeback: BitmaskWriteback {
        project: |m, p, _b| {
            let mask = m.fa_plus;
            project_fa_plus(m, p, _b, mask);
        },
        bit_mapping: BitMapping::Sequential { width: 4 },
        // Toggling the WINDOW bit hides/shows FA+ Window Options. We always
        // sync after FA+ Options toggles; sync is cheap and a no-op when
        // nothing changed.
        sync_visibility: true,
    },
};

pub(super) const FA_PLUS_WINDOW_OPTIONS: BitmaskBinding = BitmaskBinding::Generic {
    init: BitmaskInit {
        // FA+ Window Options owns bits 4..=5 of FaPlusMask (BLUE_WINDOW_10MS,
        // SPLIT_15_10MS), shifted into row-local 0..=1.
        from_profile: |p| (fa_plus_bits_from_profile(p) >> 4) & 0b0000_0011,
        get_active: |m| u32::from((m.fa_plus.bits() >> 4) & 0b0000_0011),
        set_active: |m, b| {
            debug_assert_eq!(b & !0b0000_0011u32, 0, "FA+ Window bits exceed slice width");
            let preserved = m.fa_plus.bits() & 0b1100_1111;
            m.fa_plus = FaPlusMask::from_bits_retain(preserved | (((b as u8) & 0b11) << 4));
        },
        cursor: CursorInit::FirstActiveBit,
    },
    writeback: BitmaskWriteback {
        project: |m, p, _b| {
            let mask = m.fa_plus;
            project_fa_plus(m, p, _b, mask);
        },
        bit_mapping: BitMapping::Sequential { width: 2 },
        sync_visibility: false,
    },
};
pub(super) const EARLY_DW_OPTIONS: BitmaskBinding = fanout_bitmask_binding!(
    mask = EarlyDwMask,
    bits = u8,
    state_field = early_dw,
    fields = [
        (HIDE_JUDGMENTS, hide_early_dw_judgments),
        (HIDE_FLASH, hide_early_dw_flash),
        (HIDE_COLUMN_FLASH, hide_early_dw_column_flash),
    ],
    sync_visibility = false,
);
pub(super) const RESULTS_EXTRAS: BitmaskBinding = fanout_bitmask_binding!(
    mask = ResultsExtrasMask,
    bits = u8,
    state_field = results_extras,
    fields = [
        (TRACK_EARLY_JUDGMENTS, track_early_judgments),
        (SCALE_SCATTERPLOT, scale_scatterplot),
        (DIM_POST_FAIL_SCATTER, dim_post_fail_scatter),
        (GOLF_RESULTS, show_golf_results),
    ],
    sync_visibility = false,
);

pub(super) const TARGET_SCORE_PERCENT: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        state.player_options[player_idx].target_score_percent = (new_index as u8).min(100);
        Outcome::persisted()
    },
};

pub(super) const MINI_INDICATOR: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let mini_indicator = MINI_INDICATOR_VARIANTS
            .get(new_index)
            .copied()
            .unwrap_or(MiniIndicator::None);
        let subtractive_scoring = mini_indicator == MiniIndicator::SubtractiveScoring;
        let pacemaker = mini_indicator == MiniIndicator::Pacemaker;
        state.player_options[player_idx].mini_indicator = mini_indicator;
        state.player_options[player_idx].subtractive_scoring = subtractive_scoring;
        state.player_options[player_idx].pacemaker = pacemaker;
        Outcome::persisted_with_visibility()
    },
};

pub(super) const JUDGMENT_TILT_INTENSITY: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let Some(choice) = state
            .pane()
            .row_map
            .get(row_id)
            .and_then(|r| r.choices.get(new_index))
            .cloned()
        else {
            return Outcome::NONE;
        };
        let Ok(mult) = choice.parse::<f32>() else {
            return Outcome::persisted();
        };
        let mult =
            round_to_step(mult, TILT_INTENSITY_STEP).clamp(TILT_INTENSITY_MIN, TILT_INTENSITY_MAX);
        state.player_options[player_idx].tilt_multiplier = mult;
        Outcome::persisted()
    },
};

pub(super) const AVERAGE_ERROR_BAR_INTENSITY: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let Some(choice) = state
            .pane()
            .row_map
            .get(row_id)
            .and_then(|r| r.choices.get(new_index))
            .cloned()
        else {
            return Outcome::NONE;
        };
        let parsed = choice.trim().trim_end_matches('x').trim().parse::<f32>();
        let Ok(raw) = parsed else {
            return Outcome::persisted();
        };
        let value = deadsync_profile::clamp_average_error_bar_intensity(raw);
        state.player_options[player_idx].average_error_bar_intensity = value;
        Outcome::persisted()
    },
};

pub(super) const AVERAGE_ERROR_BAR_INTERVAL: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let Some(choice) = state
            .pane()
            .row_map
            .get(row_id)
            .and_then(|r| r.choices.get(new_index))
            .cloned()
        else {
            return Outcome::NONE;
        };
        let parsed = choice.trim().trim_end_matches("ms").trim().parse::<u32>();
        let Ok(raw) = parsed else {
            return Outcome::persisted();
        };
        let value = deadsync_profile::clamp_average_error_bar_interval_ms(raw);
        state.player_options[player_idx].average_error_bar_interval_ms = value;
        Outcome::persisted()
    },
};

pub(super) const TEXT_ERROR_BAR_THRESHOLD: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let Some(choice) = state
            .pane()
            .row_map
            .get(row_id)
            .and_then(|r| r.choices.get(new_index))
            .cloned()
        else {
            return Outcome::NONE;
        };
        let Some(value) = parse_text_error_bar_threshold_ms(&choice) else {
            return Outcome::persisted();
        };
        state.player_options[player_idx].text_error_bar_threshold_ms = value;
        Outcome::persisted()
    },
};

pub(super) const LONG_ERROR_BAR_INTENSITY: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let Some(choice) = state
            .pane()
            .row_map
            .get(row_id)
            .and_then(|r| r.choices.get(new_index))
            .cloned()
        else {
            return Outcome::NONE;
        };
        let parsed = choice.trim().trim_end_matches('x').trim().parse::<f32>();
        let Ok(raw) = parsed else {
            return Outcome::persisted();
        };
        let value = deadsync_profile::clamp_long_error_bar_intensity(raw);
        state.player_options[player_idx].long_error_bar_intensity = value;
        Outcome::persisted()
    },
};

pub(super) const LONG_ERROR_BAR_THRESHOLD: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let Some(choice) = state
            .pane()
            .row_map
            .get(row_id)
            .and_then(|r| r.choices.get(new_index))
            .cloned()
        else {
            return Outcome::NONE;
        };
        let parsed = choice.trim().trim_end_matches("ms").trim().parse::<u32>();
        let Ok(raw) = parsed else {
            return Outcome::persisted();
        };
        let value = deadsync_profile::clamp_long_error_bar_threshold_ms(raw);
        state.player_options[player_idx].long_error_bar_threshold_ms = value;
        Outcome::persisted()
    },
};

pub(super) const LONG_ERROR_BAR_MIN_SAMPLES: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let Some(choice) = state
            .pane()
            .row_map
            .get(row_id)
            .and_then(|r| r.choices.get(new_index))
            .cloned()
        else {
            return Outcome::NONE;
        };
        let Ok(raw) = choice.trim().parse::<u32>() else {
            return Outcome::persisted();
        };
        let value = deadsync_profile::clamp_long_error_bar_min_samples(raw);
        state.player_options[player_idx].long_error_bar_min_samples = value;
        Outcome::persisted()
    },
};

pub(super) fn chosen_tilt_threshold_ms(
    state: &mut State,
    player_idx: usize,
    row_id: RowId,
    delta: isize,
    wrap: NavWrap,
) -> Option<u32> {
    let new_index = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)?;
    let choice = state
        .pane()
        .row_map
        .get(row_id)
        .and_then(|r| r.choices.get(new_index))?;
    parse_tilt_threshold_ms(choice)
}

pub(super) fn set_tilt_threshold_row(state: &mut State, player_idx: usize, row_id: RowId, ms: u32) {
    let needle = fmt_tilt_threshold_ms(ms);
    if let Some(row) = state.pane_mut().row_map.get_mut(row_id)
        && let Some(idx) = row
            .choices
            .iter()
            .position(|choice| choice.as_ref() == needle)
    {
        row.selected_choice_index[player_idx] = idx;
    }
}

pub(super) const JUDGMENT_TILT_MIN_THRESHOLD: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(min_ms) = chosen_tilt_threshold_ms(state, player_idx, row_id, delta, wrap) else {
            return Outcome::NONE;
        };
        let max_ms = {
            let profile = &mut state.player_options[player_idx];
            let min_ms = deadsync_profile::clamp_tilt_threshold_ms(min_ms);
            let max_ms = deadsync_profile::clamp_tilt_threshold_ms(profile.tilt_max_threshold_ms)
                .max(min_ms);
            profile.tilt_min_threshold_ms = min_ms;
            profile.tilt_max_threshold_ms = max_ms;
            max_ms
        };
        set_tilt_threshold_row(state, player_idx, RowId::JudgmentTiltMaxThreshold, max_ms);
        Outcome::persisted()
    },
};

pub(super) const JUDGMENT_TILT_MAX_THRESHOLD: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(max_ms) = chosen_tilt_threshold_ms(state, player_idx, row_id, delta, wrap) else {
            return Outcome::NONE;
        };
        let min_ms = {
            let profile = &mut state.player_options[player_idx];
            let max_ms = deadsync_profile::clamp_tilt_threshold_ms(max_ms);
            let min_ms = deadsync_profile::clamp_tilt_threshold_ms(profile.tilt_min_threshold_ms)
                .min(max_ms);
            profile.tilt_min_threshold_ms = min_ms;
            profile.tilt_max_threshold_ms = max_ms;
            min_ms
        };
        set_tilt_threshold_row(state, player_idx, RowId::JudgmentTiltMinThreshold, min_ms);
        Outcome::persisted()
    },
};

pub(super) const MEASURE_COUNTER_LOOKAHEAD: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let lookahead = (new_index as u8).min(4);
        state.player_options[player_idx].measure_counter_lookahead = lookahead;
        Outcome::persisted()
    },
};

pub(super) const CUSTOM_BLUE_FANTASTIC_WINDOW_MS: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let Some(choice) = state
            .pane()
            .row_map
            .get(row_id)
            .and_then(|r| r.choices.get(new_index))
            .cloned()
        else {
            return Outcome::NONE;
        };
        let Ok(raw) = choice.trim_end_matches("ms").parse::<u8>() else {
            return Outcome::persisted();
        };
        let ms = deadsync_profile::clamp_custom_fantastic_window_ms(raw);
        state.player_options[player_idx].custom_fantastic_window_ms = ms;
        Outcome::persisted()
    },
};

pub(super) const CROSSOVER_CUE_DURATION: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let Some(choice) = state
            .pane()
            .row_map
            .get(row_id)
            .and_then(|r| r.choices.get(new_index))
            .cloned()
        else {
            return Outcome::NONE;
        };
        let Ok(raw) = choice.trim_end_matches("ms").parse::<u16>() else {
            return Outcome::persisted();
        };
        let ms = deadsync_profile::clamp_crossover_cue_duration_ms(raw);
        state.player_options[player_idx].crossover_cue_duration_ms = ms;
        Outcome::persisted()
    },
};

pub(super) const CROSSOVER_CUE_QUANTIZATION: CustomBinding = CustomBinding {
    apply: |state, player_idx, row_id, delta, wrap| {
        let Some(new_index) = choice::cycle_choice_index(state, player_idx, row_id, delta, wrap)
        else {
            return Outcome::NONE;
        };
        let Some(choice) = state
            .pane()
            .row_map
            .get(row_id)
            .and_then(|r| r.choices.get(new_index))
            .cloned()
        else {
            return Outcome::NONE;
        };
        let Ok(raw) = choice.parse::<u8>() else {
            return Outcome::persisted();
        };
        let q = deadsync_profile::clamp_crossover_cue_quantization(raw);
        state.player_options[player_idx].crossover_cue_quantization = q;
        Outcome::persisted()
    },
};

#[inline(always)]
pub(super) fn step_stats_extra_label(setting: &StepStatsExtra) -> String {
    match setting {
        StepStatsExtra::None => tr("PlayerOptions", "StepStatsExtraNone").to_string(),
        StepStatsExtra::ErrorStats => tr("PlayerOptions", "StepStatsExtraErrorStats").to_string(),
        StepStatsExtra::Randomizer => tr("PlayerOptions", "StepStatsExtraRandomizer").to_string(),
        StepStatsExtra::Gif(name) => name.to_string(),
    }
}

