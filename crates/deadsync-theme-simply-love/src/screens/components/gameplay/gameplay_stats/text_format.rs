use super::*;

#[inline(always)]
pub(super) fn format_padded_num_inline(count: u32, digits: usize) -> InlineText {
    InlineText::format(format_args!("{count:0digits$}"))
        .expect("a padded u32 within the inline capacity fits")
}

#[inline(always)]
pub(super) fn padded_num_text(count: u32, digits: usize) -> TextContent {
    let digits = digits.clamp(1, u8::MAX as usize);
    if digits <= InlineText::CAPACITY {
        let key = (count, digits as u8);
        let text = PADDED_NUM_INLINE_CACHE.with(|cache| {
            cache
                .borrow_mut()
                .get_or_insert(key, || format_padded_num_inline(count, digits))
        });
        TextContent::Inline(text)
    } else {
        TextContent::Owned(format!("{count:0digits$}"))
    }
}

#[inline(always)]
pub(super) fn padded_num_text_in_slot(count: u32, digits: usize, slot: u8) -> TextContent {
    let digits = digits.clamp(1, u8::MAX as usize);
    if digits <= InlineText::CAPACITY {
        let key = (count, digits as u8);
        let text = PADDED_NUM_SLOT_CACHE.with(|cache| {
            let cache_slot = usize::from(slot.saturating_sub(FRAME_TEXT_STATS_COUNT_LEFT_BASE))
                .min(PADDED_NUM_SLOT_COUNT - 1);
            cache
                .borrow_mut()
                .get_or_insert(cache_slot, key, || format_padded_num_inline(count, digits))
        });
        TextContent::frame_inline_slot(text, slot)
    } else {
        TextContent::Owned(format!("{count:0digits$}"))
    }
}

#[inline(always)]
pub(super) fn padded_dim_len(full: &str, count: u32, digits: usize) -> usize {
    if count == 0 {
        digits.saturating_sub(1).min(full.len())
    } else {
        full.find(|c: char| c != '0').unwrap_or(full.len())
    }
}

#[inline(always)]
pub(super) fn padded_runs(count: u32, digits: usize) -> (TextContent, TextContent) {
    let digits = digits.clamp(1, u8::MAX as usize);
    if digits <= ZERO_RUNS.len() {
        let count_digits = if count == 0 {
            1
        } else {
            count.ilog10() as usize + 1
        };
        let dim_len = digits.saturating_sub(count_digits);
        (
            TextContent::Static(ZERO_RUNS[dim_len]),
            TextContent::inline_u32(count),
        )
    } else {
        let full = padded_num_text(count, digits);
        let split = padded_dim_len(full.as_str(), count, digits);
        (
            TextContent::Owned(full.as_str()[..split].to_owned()),
            TextContent::Owned(full.as_str()[split..].to_owned()),
        )
    }
}

pub(super) fn blue_window_label(ms: i32) -> Arc<str> {
    use crate::i18n::tr_fmt;
    Arc::from(tr_fmt(
        "Gameplay",
        "BlueWindowLabel",
        &[("ms", &ms.to_string())],
    ))
}

#[inline(always)]
pub(super) fn padded_runs_for_window(
    count: u32,
    digits: usize,
    disabled: bool,
    slot: u8,
) -> (TextContent, TextContent) {
    if disabled {
        (
            padded_num_text_in_slot(count, digits, slot),
            TextContent::default(),
        )
    } else {
        let (dim, bright) = padded_runs(count, digits);
        (dim, bright.with_frame_inline_slot(slot))
    }
}

#[inline(always)]
pub(super) fn count_text_slot(player: usize, row: usize, right_aligned: bool) -> u8 {
    if right_aligned {
        FRAME_TEXT_STATS_COUNT_RIGHT_BASE + row.min(FRAME_TEXT_STATS_COUNT_ROWS as usize - 1) as u8
    } else {
        FRAME_TEXT_STATS_COUNT_LEFT_BASE
            + (player.min(MAX_PLAYERS - 1) * FRAME_TEXT_STATS_COUNT_ROWS as usize
                + row.min(FRAME_TEXT_STATS_COUNT_ROWS as usize - 1)) as u8
    }
}

pub(super) fn peak_nps_text(peak: f32) -> Arc<str> {
    use crate::i18n::tr_fmt;
    Arc::from(tr_fmt(
        "Gameplay",
        "PeakNps",
        &[("peak_nps", &format!("{:.2}", peak.max(0.0)))],
    ))
}

#[inline(always)]
pub(super) fn format_game_time(seconds: u32, mode: u8) -> InlineText {
    let seconds = u64::from(seconds);
    let minutes = seconds / 60;
    let secs = seconds % 60;
    match mode {
        0 => {
            let hours = seconds / 3600;
            let mins = (seconds % 3600) / 60;
            InlineText::format(format_args!("{hours}:{mins:02}:{secs:02}"))
        }
        1 => InlineText::format(format_args!("{minutes:02}:{secs:02}")),
        _ => InlineText::format(format_args!("{minutes}:{secs:02}")),
    }
    .expect("a u32 game time always fits the inline text payload")
}

#[inline(always)]
pub(super) fn game_time_text(seconds: u32, mode: u8, slot: usize) -> TextContent {
    let slot = slot.min(3);
    let key = (seconds, mode);
    let text = GAME_TIME_SLOT_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .get_or_insert(slot, key, || format_game_time(seconds, mode))
    });
    TextContent::frame_inline_slot(text, FRAME_TEXT_TIME_BASE + slot as u8)
}

#[inline(always)]
pub(super) fn timing_tenths(ms: f32) -> i32 {
    if ms.is_finite() {
        (ms * 10.0).round() as i32
    } else {
        0
    }
}

#[inline(always)]
pub(super) fn live_timing_pair_text_in_slot(recent_ms: f32, all_ms: f32, slot: usize) -> TextContent {
    let key = (timing_tenths(recent_ms), timing_tenths(all_ms));
    if key.0.unsigned_abs() > 9_999 || key.1.unsigned_abs() > 9_999 {
        return TextContent::Owned(format!(
            "{:.1}/{:.1}",
            key.0 as f32 * 0.1,
            key.1 as f32 * 0.1
        ));
    }
    let text = LIVE_TIMING_INLINE_CACHE.with(|cache| {
        cache.borrow_mut().get_or_insert(slot, key, || {
            InlineText::format(format_args!(
                "{:.1}/{:.1}",
                key.0 as f32 * 0.1,
                key.1 as f32 * 0.1
            ))
            .expect("two rounded f32 timing values always fit the inline text payload")
        })
    });
    TextContent::frame_inline_slot(text, FRAME_TEXT_LIVE_TIMING_BASE + slot.min(5) as u8)
}

#[inline(always)]
pub(super) const fn live_timing_stat_mask(index: usize) -> profile_data::LiveTimingStatsMask {
    match index {
        0 => profile_data::LiveTimingStatsMask::MEAN,
        1 => profile_data::LiveTimingStatsMask::MEAN_ABS,
        _ => profile_data::LiveTimingStatsMask::MAX,
    }
}

#[inline(always)]
pub(super) fn live_timing_enabled_count(mask: profile_data::LiveTimingStatsMask) -> usize {
    usize::from(mask.contains(profile_data::LiveTimingStatsMask::MEAN))
        + usize::from(mask.contains(profile_data::LiveTimingStatsMask::MEAN_ABS))
        + usize::from(mask.contains(profile_data::LiveTimingStatsMask::MAX))
}

#[inline(always)]
pub(super) fn game_time_mode(total_seconds: f32) -> u8 {
    if total_seconds >= 3600.0 {
        0
    } else if total_seconds >= 600.0 {
        1
    } else {
        2
    }
}

#[inline(always)]
pub(super) fn game_time_key(seconds: f32, total_seconds: f32) -> (u32, u8) {
    (seconds.max(0.0) as u32, game_time_mode(total_seconds))
}


#[inline(always)]
pub(super) fn glyph_width_scaled(
    metrics_font: &font::Font,
    all_fonts: &font::FontMap,
    ch: char,
    zoom: f32,
) -> f32 {
    font::find_glyph(metrics_font, ch, all_fonts).map_or(0, |glyph| glyph.advance_i32) as f32 * zoom
}

#[inline(always)]
pub(super) fn push_versus_count_texts(
    actors: &mut Vec<Actor>,
    font: &'static str,
    is_p1: bool,
    anchor_x: f32,
    y: f32,
    digit_w: f32,
    numbers_zoom_x: f32,
    numbers_zoom_y: f32,
    dim_text: TextContent,
    bright_text: TextContent,
    dim: [f32; 4],
    bright: [f32; 4],
    z: i16,
) {
    let dim_len = dim_text.len() as f32;
    let bright_len = bright_text.len() as f32;
    if is_p1 {
        if !dim_text.is_empty() {
            let mut a = act!(text:
                font(font): settext(dim_text):
                align(0.0, 0.5): xy(anchor_x, y):
                zoom(numbers_zoom_y):
                diffuse(dim[0], dim[1], dim[2], dim[3]):
                z(z):
                horizalign(left)
            );
            if let Actor::Text { scale, .. } = &mut a {
                scale[0] = numbers_zoom_x;
                scale[1] = numbers_zoom_y;
            }
            actors.push(a);
        }
        if !bright_text.is_empty() {
            let mut a = act!(text:
                font(font): settext(bright_text):
                align(0.0, 0.5): xy(dim_len.mul_add(digit_w, anchor_x), y):
                zoom(numbers_zoom_y):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(z):
                horizalign(left)
            );
            if let Actor::Text { scale, .. } = &mut a {
                scale[0] = numbers_zoom_x;
                scale[1] = numbers_zoom_y;
            }
            actors.push(a);
        }
    } else {
        if !bright_text.is_empty() {
            let mut a = act!(text:
                font(font): settext(bright_text):
                align(1.0, 0.5): xy(anchor_x, y):
                zoom(numbers_zoom_y):
                diffuse(bright[0], bright[1], bright[2], bright[3]):
                z(z):
                horizalign(right)
            );
            if let Actor::Text { scale, .. } = &mut a {
                scale[0] = numbers_zoom_x;
                scale[1] = numbers_zoom_y;
            }
            actors.push(a);
        }
        if !dim_text.is_empty() {
            let mut a = act!(text:
                font(font): settext(dim_text):
                align(1.0, 0.5): xy(bright_len.mul_add(-digit_w, anchor_x), y):
                zoom(numbers_zoom_y):
                diffuse(dim[0], dim[1], dim[2], dim[3]):
                z(z):
                horizalign(right)
            );
            if let Actor::Text { scale, .. } = &mut a {
                scale[0] = numbers_zoom_x;
                scale[1] = numbers_zoom_y;
            }
            actors.push(a);
        }
    }
}

#[inline(always)]
pub(super) fn cached_game_time_width_for_key(
    key: (u32, u8),
    slot: usize,
    asset_manager: &dyn AssetView,
) -> f32 {
    GAME_TIME_WIDTH_SLOT_CACHE.with(|cache| {
        cache.borrow_mut().get_or_insert(slot, key, || {
            let text = format_game_time(key.0, key.1);
            asset_manager
                .with_fonts(|all_fonts| {
                    asset_manager.with_font("miso", |f| {
                        font::measure_line_width_logical(f, text.as_str(), all_fonts) as f32
                    })
                })
                .unwrap_or(0.0)
        })
    })
}

#[inline(always)]
pub(super) fn digit_text(digit: u8) -> Arc<str> {
    if digit.is_ascii_digit() {
        DIGIT_TEXT[(digit - b'0') as usize].clone()
    } else {
        Arc::<str>::from("")
    }
}

pub(super) fn prewarm_count_static_text(
    cache: &mut TextLayoutCache,
    fonts: &font::FontMap,
    font_name: &'static str,
    digits: usize,
) {
    for zeroes in ZERO_RUNS.iter().take(digits.min(ZERO_RUNS.len())) {
        cache.prewarm_text(fonts, font_name, zeroes, None);
    }
    for digit in DIGIT_TEXT.iter() {
        cache.prewarm_text(fonts, font_name, digit.as_ref(), None);
    }
}

pub fn prewarm_text_layout(
    cache: &mut TextLayoutCache,
    fonts: &font::FontMap,
    asset_manager: &dyn AssetView,
    state: &impl GameplayScreenView,
) {
    prewarm_score_counter_layout(cache, fonts, gameplay_font_key(state, FontRole::Numbers));
    let mut max_count = 0u32;
    for player in 0..state.num_players() {
        let totals = state.display_totals_for_player(player);
        max_count = max_count
            .max(totals.total_steps)
            .max(totals.holds_total)
            .max(totals.rolls_total)
            .max(totals.mines_total);
        for (achieved, total) in step_stats_hmr_counts(state, player) {
            max_count = max_count.max(achieved).max(total);
        }
    }
    let digits = if max_count > 0 {
        (max_count.ilog10() as usize + 1).max(4)
    } else {
        4
    };
    let count_font = gameplay_font_key(state, FontRole::ScreenEval);
    prewarm_count_static_text(cache, fonts, count_font, digits);
    // Seed the fixed inline formatter for the disabled full-width counter. The
    // changing value itself is handled by a prepared row slot.
    let _ = padded_num_text(0, digits);
    let end_seconds = deadsync_core::song_time::song_time_ns_to_seconds(
        state.music_end_time_ns().max(state.notes_end_time_ns()),
    )
    .ceil()
    .max(0.0) as u32;
    let display_end_seconds = step_stats_time_display(state, 0)
        .total_seconds
        .ceil()
        .max(0.0) as u32;
    let end_seconds = end_seconds.max(display_end_seconds);
    let mode = game_time_mode(end_seconds as f32);
    let _ = cached_game_time_width_for_key((end_seconds, mode), 0, asset_manager);
    let _ = cached_game_time_width_for_key((end_seconds, mode), 2, asset_manager);
    let _ = cached_game_time_width_for_key(
        (9 * 60 + 59, 2),
        GAME_TIME_WIDTH_BASELINE_SLOT,
        asset_manager,
    );
    for player in 0..state.num_players() {
        let display = step_stats_time_display(state, player);
        let remaining = (display.total_seconds - display.elapsed_seconds).max(0.0);
        let key = game_time_key(remaining, display.total_seconds);
        let _ = cached_game_time_width_for_key(key, player * 2 + 1, asset_manager);
    }
    cache.prewarm_text(fonts, "miso", time_total_text(state).as_ref(), None);
    cache.prewarm_text(fonts, "miso", &tr("Gameplay", "TimeSong"), None);
    cache.prewarm_text(fonts, "miso", &tr("Gameplay", "TimeCourse"), None);
    cache.prewarm_text(fonts, "miso", &time_remaining_text(state), None);
    cache.prewarm_text(fonts, "miso", SLASH_TEXT.as_ref(), None);
    for label in LIVE_TIMING_LABELS.iter() {
        cache.prewarm_text(fonts, "miso", label.as_ref(), None);
    }
    for label in &state.presentation().gameplay_stats_text.step_info {
        cache.prewarm_text(fonts, "miso", label.as_ref(), None);
    }
    for label in &state.presentation().gameplay_stats_text.holds_mines_rolls {
        cache.prewarm_text(fonts, "miso", label.as_ref(), None);
    }
    for label in &state.presentation().gameplay_stats_text.judgments {
        cache.prewarm_text(fonts, "miso", label.as_ref(), None);
    }
    for player in 0..state.num_players() {
        cache.prewarm_text(fonts, "miso", state.presentation().song_full_title.as_ref(), None);
        cache.prewarm_text(
            fonts,
            "miso",
            state.presentation().gameplay_stats_text.song_artist.as_ref(),
            None,
        );
        cache.prewarm_text(fonts, "miso", state.presentation().pack_label.as_ref(), None);
        for description in &state.presentation().gameplay_stats_text.descriptions[player] {
            cache.prewarm_text(fonts, "miso", description.as_ref(), None);
        }
        let peak = state.presentation().gameplay_stats_text.peak_nps(player);
        cache.prewarm_text(fonts, "miso", peak.as_ref(), None);
    }
}

pub(super) fn prewarm_clock_slots(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
) {
    let numeric_glyphs =
        InlineText::copy_from(":0123456789").expect("the clock glyph domain fits inline");
    for side in 0..2 {
        let align = if side == 0 {
            TextAlign::Left
        } else {
            TextAlign::Right
        };
        for row in 0..2 {
            prewarm_prepared_inline_text_slot(
                cache,
                scratch,
                fonts,
                "miso",
                numeric_glyphs,
                FRAME_TEXT_TIME_BASE + (side * 2 + row) as u8,
                align,
                FRAME_TEXT_VERTEX_BUFFERS,
            );
        }
    }
}

pub(super) fn prewarm_count_slots(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
    font_name: &'static str,
    num_players: usize,
) {
    let count_glyphs =
        InlineText::copy_from("0123456789").expect("the count glyph domain fits inline");
    for player in 0..num_players.min(MAX_PLAYERS) {
        for row in 0..FRAME_TEXT_STATS_COUNT_ROWS {
            let slot =
                FRAME_TEXT_STATS_COUNT_LEFT_BASE + player as u8 * FRAME_TEXT_STATS_COUNT_ROWS + row;
            let _ = padded_num_text_in_slot(0, 4, slot);
            prewarm_prepared_inline_text_slot(
                cache,
                scratch,
                fonts,
                font_name,
                count_glyphs,
                slot,
                TextAlign::Left,
                FRAME_TEXT_VERTEX_BUFFERS,
            );
        }
    }
    if num_players > 1 {
        for row in 0..FRAME_TEXT_STATS_COUNT_ROWS {
            let slot = FRAME_TEXT_STATS_COUNT_RIGHT_BASE + row;
            let _ = padded_num_text_in_slot(0, 4, slot);
            prewarm_prepared_inline_text_slot(
                cache,
                scratch,
                fonts,
                font_name,
                count_glyphs,
                slot,
                TextAlign::Right,
                FRAME_TEXT_VERTEX_BUFFERS,
            );
        }
    }
}

/// Prepares the fixed clock, step-count, and live-timing glyph slots used by a
/// gameplay screen. Each slot owns one actor's alignment and reusable geometry.
/// # Panics
///
/// Panics if an internal state invariant is violated.
pub fn prewarm_frame_text_scratch(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
    state: &impl GameplayScreenView,
) {
    prewarm_clock_slots(cache, scratch, fonts);
    prewarm_count_slots(
        cache,
        scratch,
        fonts,
        gameplay_font_key(state, FontRole::ScreenEval),
        state.num_players(),
    );

    let glyph_domain =
        InlineText::copy_from("-./0123456789").expect("the live-timing glyph domain fits inline");
    for player in 0..state.num_players() {
        let profile = &state.profiles()[player];
        if !profile.live_timing_stats {
            continue;
        }
        for index in 0..LIVE_TIMING_LABELS.len() {
            if !profile
                .live_timing_stats_mask
                .contains(live_timing_stat_mask(index))
            {
                continue;
            }
            prewarm_prepared_inline_text_slot(
                cache,
                scratch,
                fonts,
                "miso",
                glyph_domain,
                FRAME_TEXT_LIVE_TIMING_BASE + (player * LIVE_TIMING_LABELS.len() + index) as u8,
                if player == 0 {
                    TextAlign::Left
                } else {
                    TextAlign::Right
                },
                FRAME_TEXT_VERTEX_BUFFERS,
            );
        }
    }
}

