use super::*;

thread_local! {
    static RATE_TEXT_CACHE: RefCell<TextCache<u32>> = RefCell::new(text_cache_with_capacity(128));
    static METER_TEXT_CACHE: RefCell<TextCache<u32>> = RefCell::new(text_cache_with_capacity(64));
    static AUTOSYNC_TEXT_CACHE: RefCell<TextCache<AutosyncTextKey>> =
        RefCell::new(text_cache_with_capacity(256));
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct AutosyncTextKey {
    pub(super) mode: u8,
    pub(super) old_offset_bits: u32,
    pub(super) new_offset_bits: u32,
    pub(super) stddev_bits: u32,
    pub(super) sample_count: u16,
}

#[inline(always)]
pub(super) fn empty_text() -> Arc<str> {
    static EMPTY: OnceLock<Arc<str>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::<str>::from("")).clone()
}

#[inline(always)]
pub(super) fn quantize_tenths_u32(value: f32) -> u32 {
    let value = if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    };
    ((value * 10.0).round()).clamp(0.0, u32::MAX as f32) as u32
}

#[inline(always)]
pub(super) fn cached_rate_text(rate: f32) -> Arc<str> {
    let rate = if rate.is_finite() { rate } else { 1.0 };
    if (rate - 1.0).abs() <= 0.001 {
        return empty_text();
    }
    cached_text(&RATE_TEXT_CACHE, rate.to_bits(), TEXT_CACHE_LIMIT, || {
        tr_fmt(
            "Gameplay",
            "RateDisplay",
            &[("rate", &format!("{rate:.2}"))],
        )
        .to_string()
    })
}

pub(super) fn owned_bpm_text(bpm: f64, show_decimal: bool) -> String {
    if !bpm.is_finite() {
        return "0".to_owned();
    }
    if !show_decimal {
        let rounded = bpm.round().max(0.0);
        return format!("{rounded:.0}");
    }
    let rounded_thousandth = (bpm * 1_000.0).round() / 1_000.0;
    let rounded_thousandth = rounded_thousandth.max(0.0);
    let mut text = format!("{rounded_thousandth:.3}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

#[inline]
pub(super) fn inline_bpm_text(bpm: f64, show_decimal: bool) -> Option<InlineText> {
    if !bpm.is_finite() {
        return InlineText::copy_from("0");
    }
    if !show_decimal {
        let rounded = bpm.round().max(0.0);
        if rounded > f64::from(u32::MAX) {
            return None;
        }
        let mut text = InlineText::new();
        return text.push_u32(rounded as u32).then_some(text);
    }

    let scaled = (bpm * 1_000.0).round().max(0.0);
    if scaled > f64::from(u32::MAX).mul_add(1_000.0, 999.0) {
        return None;
    }
    let scaled = scaled as u64;
    let whole = (scaled / 1_000) as u32;
    let fraction = (scaled % 1_000) as u16;
    let mut text = InlineText::new();
    if !text.push_u32(whole) || fraction == 0 {
        return (fraction == 0).then_some(text);
    }
    if !text.push_ascii(b'.') {
        return None;
    }
    let hundreds = (fraction / 100) as u8;
    let tens = ((fraction / 10) % 10) as u8;
    let ones = (fraction % 10) as u8;
    let wrote = text.push_ascii(b'0' + hundreds)
        && (fraction.is_multiple_of(100)
            || (text.push_ascii(b'0' + tens)
                && (fraction.is_multiple_of(10) || text.push_ascii(b'0' + ones))));
    wrote.then_some(text)
}

#[inline(always)]
pub(super) fn display_bpm(base_bpm: f32, music_rate: f32) -> f64 {
    let rate = if music_rate.is_finite() {
        f64::from(music_rate)
    } else {
        1.0
    };
    if base_bpm.is_finite() {
        f64::from(base_bpm) * rate
    } else {
        0.0
    }
}

pub(super) enum GameplayBpmText {
    Inline(InlineText),
    Shared(Arc<str>),
}

/// Song-owned current-BPM formatter for the game/render frame thread.
///
/// Capacity/lifetime: one last-value entry plus one prepared geometry slot for
/// the gameplay screen. Warmup happens during transition text prewarm. Normal
/// BPM values through `u32::MAX` format into 14 stack bytes; stable frames only
/// compare the key and copy that payload. There is no lookup, pruning,
/// synchronization, or eviction. Values too wide for the fixed payload retain
/// the previous owned-string behavior as a cold compatibility fallback. The
/// screen transition drops that fallback. Worst normal-frame work is ten
/// decimal digit writes plus the optional three fractional digits.
pub(super) struct GameplayBpmTextPlan {
    pub(super) key: (u64, bool),
    pub(super) text: GameplayBpmText,
}

impl GameplayBpmTextPlan {
    pub(super) fn new(bpm: f64, show_decimal: bool) -> Self {
        Self {
            key: (bpm.to_bits(), show_decimal),
            text: Self::format(bpm, show_decimal),
        }
    }

    #[inline(always)]
    pub(super) fn resolve(&mut self, bpm: f64, show_decimal: bool) -> TextContent {
        let key = (bpm.to_bits(), show_decimal);
        if self.key != key {
            self.key = key;
            self.text = Self::format(bpm, show_decimal);
        }
        match &self.text {
            GameplayBpmText::Inline(text) => TextContent::frame_inline_slot(*text, FRAME_TEXT_BPM),
            GameplayBpmText::Shared(text) => TextContent::Shared(Arc::clone(text)),
        }
    }

    #[cold]
    pub(super) fn format(bpm: f64, show_decimal: bool) -> GameplayBpmText {
        inline_bpm_text(bpm, show_decimal).map_or_else(
            || GameplayBpmText::Shared(Arc::from(owned_bpm_text(bpm, show_decimal))),
            GameplayBpmText::Inline,
        )
    }
}

impl Default for GameplayBpmTextPlan {
    fn default() -> Self {
        Self::new(0.0, false)
    }
}

pub(super) struct GameplayLifeTextPlan {
    pub(super) cached: [Cell<Option<(u16, InlineText)>>; MAX_PLAYERS],
}

impl GameplayLifeTextPlan {
    pub(super) fn new() -> Self {
        Self {
            cached: std::array::from_fn(|_| Cell::new(None)),
        }
    }

    #[inline(always)]
    pub(super) fn resolve(&self, life_percent: f32, player: usize) -> TextContent {
        let key = quantize_tenths_u32(life_percent).min(1_000) as u16;
        let player = player.min(MAX_PLAYERS - 1);
        let text = match self.cached[player].get() {
            Some((cached, text)) if cached == key => text,
            _ => {
                let mut text = InlineText::new();
                let whole = u32::from(key) / 10;
                let tenth = (key % 10) as u8;
                let wrote_whole = text.push_u32(whole);
                let wrote_dot = text.push_ascii(b'.');
                let wrote_tenth = text.push_ascii(b'0' + tenth);
                let wrote_percent = text.push_ascii(b'%');
                debug_assert!(wrote_whole && wrote_dot && wrote_tenth && wrote_percent);
                self.cached[player].set(Some((key, text)));
                text
            }
        };
        TextContent::frame_inline_slot(text, FRAME_TEXT_LIFE_BASE + player as u8)
    }
}

#[inline]
pub(super) fn rainbow_life_color(elapsed: f32) -> [f32; 4] {
    let through = (finite_nonnegative(elapsed) / 2.0).rem_euclid(1.0);
    let between = ((through + 0.25) * std::f32::consts::TAU)
        .sin()
        .mul_add(0.5, 0.5);
    let phase = between * std::f32::consts::TAU;
    let r = phase.cos().mul_add(0.5, 0.5);
    let g = (phase + std::f32::consts::TAU / 3.0)
        .cos()
        .mul_add(0.5, 0.5);
    let b = (phase + 2.0 * std::f32::consts::TAU / 3.0)
        .cos()
        .mul_add(0.5, 0.5);
    [r, g, b, 1.0]
}

#[inline]
pub(super) fn responsive_life_color(life: f32) -> [f32; 4] {
    let life = life.clamp(0.0, 1.0);
    if life >= 0.9 {
        [0.0, 1.0, ((life - 0.9) * 10.0).clamp(0.0, 1.0), 1.0]
    } else if life >= 0.5 {
        [((0.9 - life) * 2.5).clamp(0.0, 1.0), 1.0, 0.0, 1.0]
    } else {
        [1.0, ((life - 0.2) * (10.0 / 3.0)).clamp(0.0, 1.0), 0.0, 1.0]
    }
}

#[inline]
pub(super) fn life_fill_color(
    profile: &profile_data::Profile,
    life: f32,
    dead: bool,
    elapsed: f32,
    fallback: impl FnOnce() -> [f32; 4],
) -> [f32; 4] {
    if !dead && life >= 1.0 {
        if profile.rainbow_max {
            rainbow_life_color(elapsed)
        } else {
            [1.0; 4]
        }
    } else if profile.responsive_colors {
        responsive_life_color(life)
    } else {
        fallback()
    }
}

#[inline]
pub(super) fn surround_life_color(profile: &profile_data::Profile, life: f32, elapsed: f32) -> [f32; 4] {
    let mut color = if profile.responsive_colors {
        let mut color = responsive_life_color(life);
        color[3] = 0.2;
        color
    } else {
        [0.2, 0.2, 0.2, 1.0]
    };
    if life >= 1.0 && profile.rainbow_max {
        color = rainbow_life_color(elapsed);
        color[3] = if profile.responsive_colors { 0.2 } else { 1.0 };
    }
    color
}

#[inline]
pub(super) fn visible_life_percent_text(
    text_plan: &GameplayLifeTextPlan,
    player: usize,
    life_percent: f32,
    lifemeter_type: profile_data::LifeMeterType,
    enabled: bool,
    standard_layout_visible: bool,
) -> Option<TextContent> {
    let visible = enabled
        && match lifemeter_type {
            profile_data::LifeMeterType::Standard => standard_layout_visible,
            profile_data::LifeMeterType::Vertical => true,
            profile_data::LifeMeterType::Surround => false,
        };
    visible.then(|| text_plan.resolve(life_percent, player))
}

#[inline]
pub(super) fn life_swoosh_velocity_x(state: &impl GameplayScreenView, player: usize) -> f32 {
    let song_position = state.notefield_song_position(player);
    if song_position.is_in_freeze || song_position.is_in_delay {
        0.0
    } else {
        -(song_position.bpm / 60.0 * 0.5)
    }
}

pub(super) fn prewarm_life_text_slots(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
    num_players: usize,
) {
    let life_glyphs =
        InlineText::copy_from(".%0123456789").expect("the life-percent glyph domain fits inline");
    for player in 0..num_players.min(MAX_PLAYERS) {
        prewarm_prepared_inline_text_slot(
            cache,
            scratch,
            fonts,
            "miso",
            life_glyphs,
            FRAME_TEXT_LIFE_BASE + player as u8,
            TextAlign::Left,
            FRAME_TEXT_VERTEX_BUFFERS,
        );
    }
}

pub(super) fn prewarm_bpm_text_slot(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
) {
    let bpm_glyphs =
        InlineText::copy_from(".0123456789").expect("the BPM glyph domain fits inline");
    prewarm_prepared_inline_text_slot(
        cache,
        scratch,
        fonts,
        "miso",
        bpm_glyphs,
        FRAME_TEXT_BPM,
        TextAlign::Center,
        FRAME_TEXT_VERTEX_BUFFERS,
    );
}

#[inline(always)]
pub(super) fn cached_meter_text(meter: u32) -> Arc<str> {
    cached_text(&METER_TEXT_CACHE, meter, TEXT_CACHE_LIMIT, || {
        meter.to_string()
    })
}

#[inline(always)]
pub(super) fn quantize_offset_seconds(v: f32) -> f32 {
    let step = 0.001_f32;
    (v / step).round() * step
}

#[inline(always)]
pub(super) fn quantized_offset_changed(start: f32, new: f32) -> bool {
    let delta = quantize_offset_seconds(new) - quantize_offset_seconds(start);
    !(delta.abs() < 0.000_1_f32)
}

#[inline(always)]
pub(super) fn quantized_offset_change_line(label: &str, start: f32, new: f32) -> Option<String> {
    let start_q = quantize_offset_seconds(start);
    let new_q = quantize_offset_seconds(new);
    let delta_q = new_q - start_q;
    if delta_q.abs() < 0.000_1_f32 {
        return None;
    }
    let direction = if delta_q > 0.0 { "earlier" } else { "later" };
    Some(format!(
        "{label} from {start_q:+.3} to {new_q:+.3} (notes {direction})"
    ))
}

pub(super) fn sync_offset_overlay_message_from_values(
    initial_global_offset: f32,
    global_offset: f32,
    initial_song_offset: f32,
    song_offset: f32,
) -> Option<String> {
    let mut message = String::new();
    if let Some(global_line) =
        quantized_offset_change_line("Global Offset", initial_global_offset, global_offset)
    {
        message.push_str(&global_line);
    }
    if let Some(song_line) =
        quantized_offset_change_line("Song offset", initial_song_offset, song_offset)
    {
        if !message.is_empty() {
            message.push('\n');
        }
        message.push_str(&song_line);
    }
    (!message.is_empty()).then_some(message)
}

pub(super) fn sync_offset_overlay_message(state: &impl GameplayScreenView) -> Option<String> {
    sync_offset_overlay_message_from_values(
        state.initial_global_offset_seconds(),
        state.global_offset_seconds(),
        state.initial_song_offset_seconds(),
        state.song_offset_seconds(),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SyncOverlayTextKey {
    pub(super) autoplay_enabled: bool,
    pub(super) timing_tick_status: Option<&'static str>,
    pub(super) autosync_status: Option<&'static str>,
    pub(super) initial_global_offset_bits: u32,
    pub(super) global_offset_bits: u32,
    pub(super) initial_song_offset_bits: u32,
    pub(super) song_offset_bits: u32,
}

#[derive(Clone, Copy)]
pub(super) struct SyncOverlayTextInput<'a> {
    pub(super) autoplay_enabled: bool,
    pub(super) replay_status: Option<&'a Arc<str>>,
    pub(super) timing_tick_status: Option<&'static str>,
    pub(super) autosync_status: Option<&'static str>,
    pub(super) initial_global_offset: f32,
    pub(super) global_offset: f32,
    pub(super) initial_song_offset: f32,
    pub(super) song_offset: f32,
}

impl SyncOverlayTextInput<'_> {
    #[inline(always)]
    pub(super) fn is_idle(self) -> bool {
        !self.autoplay_enabled
            && self.timing_tick_status.is_none()
            && self.autosync_status.is_none()
            && !quantized_offset_changed(self.initial_global_offset, self.global_offset)
            && !quantized_offset_changed(self.initial_song_offset, self.song_offset)
    }

    pub(super) fn key(self) -> SyncOverlayTextKey {
        SyncOverlayTextKey {
            autoplay_enabled: self.autoplay_enabled,
            timing_tick_status: self.timing_tick_status,
            autosync_status: self.autosync_status,
            initial_global_offset_bits: quantize_offset_seconds(self.initial_global_offset)
                .to_bits(),
            global_offset_bits: quantize_offset_seconds(self.global_offset).to_bits(),
            initial_song_offset_bits: quantize_offset_seconds(self.initial_song_offset).to_bits(),
            song_offset_bits: quantize_offset_seconds(self.song_offset).to_bits(),
        }
    }
}

#[derive(Default)]
pub(super) struct SyncOverlayTextCache {
    pub(super) initialized: bool,
    pub(super) key: Option<SyncOverlayTextKey>,
    pub(super) replay_status: Option<Arc<str>>,
    pub(super) value: Option<(Arc<str>, usize)>,
}

impl SyncOverlayTextCache {
    pub(super) fn resolve(&mut self, input: SyncOverlayTextInput<'_>) -> Option<(Arc<str>, usize)> {
        let key = input.key();
        let replay_unchanged =
            self.replay_status.as_deref() == input.replay_status.map(AsRef::as_ref);
        if self.initialized && self.key == Some(key) && replay_unchanged {
            return self
                .value
                .as_ref()
                .map(|(text, line_count)| (Arc::clone(text), *line_count));
        }

        let value = compose_sync_overlay_text(input);
        self.initialized = true;
        self.key = Some(key);
        self.replay_status = input.replay_status.cloned();
        self.value = value
            .as_ref()
            .map(|(text, line_count)| (Arc::clone(text), *line_count));
        value
    }
}

pub(super) fn autoplay_overlay_text() -> Arc<str> {
    static AUTOPLAY: OnceLock<Arc<str>> = OnceLock::new();
    Arc::clone(AUTOPLAY.get_or_init(|| Arc::from("AutoPlay")))
}

pub(super) fn compose_sync_overlay_text(input: SyncOverlayTextInput<'_>) -> Option<(Arc<str>, usize)> {
    let mut lines = [""; 4];
    let mut line_count = 0usize;
    let mut total_len = 0usize;
    let sync_message = sync_offset_overlay_message_from_values(
        input.initial_global_offset,
        input.global_offset,
        input.initial_song_offset,
        input.song_offset,
    );
    if input.autoplay_enabled {
        let line = input.replay_status.map(AsRef::as_ref).unwrap_or("AutoPlay");
        lines[line_count] = line;
        line_count += 1;
        total_len += line.len();
    }
    if let Some(line) = input.timing_tick_status {
        lines[line_count] = line;
        line_count += 1;
        total_len += line.len();
    }
    if let Some(line) = input.autosync_status {
        lines[line_count] = line;
        line_count += 1;
        total_len += line.len();
    }
    if let Some(line) = sync_message.as_deref() {
        lines[line_count] = line;
        line_count += 1;
        total_len += line.len();
    }
    if line_count == 0 {
        return None;
    }
    if line_count == 1 && input.autoplay_enabled {
        let text = input
            .replay_status
            .map(Arc::clone)
            .unwrap_or_else(autoplay_overlay_text);
        return Some((text, 1));
    }
    // Offset overlay text changes during live tweaks, so build this combined
    // string from current state instead of caching by pointer identity.
    let mut out = String::with_capacity(total_len + line_count.saturating_sub(1));
    out.push_str(lines[0]);
    for line in &lines[1..line_count] {
        out.push('\n');
        out.push_str(line);
    }
    Some((Arc::<str>::from(out), line_count))
}

pub(super) fn resolve_sync_overlay_text(
    cache: &RefCell<SyncOverlayTextCache>,
    input: SyncOverlayTextInput<'_>,
) -> Option<(Arc<str>, usize)> {
    if input.is_idle() {
        return None;
    }
    cache.borrow_mut().resolve(input)
}

pub(super) fn sync_overlay_text(state: &impl GameplayScreenView) -> Option<(Arc<str>, usize)> {
    let input = SyncOverlayTextInput {
        autoplay_enabled: state.autoplay_enabled(),
        replay_status: state.presentation().replay_status_text.as_ref(),
        timing_tick_status: state.timing_tick_status_line(),
        autosync_status: autosync_mode_status_line(state.autosync_mode()),
        initial_global_offset: state.initial_global_offset_seconds(),
        global_offset: state.global_offset_seconds(),
        initial_song_offset: state.initial_song_offset_seconds(),
        song_offset: state.song_offset_seconds(),
    };
    resolve_sync_overlay_text(&state.presentation().sync_overlay_text_cache, input)
}

pub(super) fn push_sync_overlay(actors: &mut Vec<Actor>, state: &impl GameplayScreenView) {
    let status_line_count = if let Some((status_text, line_count)) = sync_overlay_text(state) {
        if let Some(hud) = &state.presentation().hud
            && status_text.as_ref() == "AutoPlay"
        {
            (hud.autoplay_label)(actors);
        } else {
            actors.push(act!(text:
                font("miso"):
                settext(status_text):
                align(0.5, 0.5):
                xy(screen_center_x(), screen_center_y() + 150.0):
                horizalign(center):
                shadowlength(2.0):
                strokecolor(0.0, 0.0, 0.0, 1.0):
                diffuse(1.0, 1.0, 1.0, 1.0):
                z(TOP_SCREEN_HUD_Z)
            ));
        }
        line_count
    } else {
        0
    };

    if let Some((flash, alpha)) = state.toggle_flash_text() {
        let y = if status_line_count == 0 {
            screen_center_y() + 150.0
        } else {
            20.0f32.mul_add(status_line_count as f32, screen_center_y() + 150.0)
        };
        actors.push(act!(text:
            font("miso"):
            settext(flash):
            align(0.5, 0.5):
            xy(screen_center_x(), y):
            shadowlength(2.0):
            strokecolor(0.0, 0.0, 0.0, alpha):
            diffuse(1.0, 1.0, 1.0, alpha):
            z(TOP_SCREEN_HUD_Z)
        ));
    }

    if state.autosync_mode() == AutosyncMode::Off {
        return;
    }
    let (old_offset, new_offset) = if state.autosync_mode() == AutosyncMode::Machine {
        (
            state.initial_global_offset_seconds(),
            state.global_offset_seconds(),
        )
    } else {
        (
            state.initial_song_offset_seconds(),
            state.song_offset_seconds(),
        )
    };
    let adjustments = cached_autosync_text(state, old_offset, new_offset);
    actors.push(act!(text:
        font("miso"):
        settext(adjustments):
        align(0.5, 0.5):
        xy(screen_center_x() + 160.0, screen_center_y()):
        horizalign(center):
        diffuse(1.0, 1.0, 1.0, 1.0):
        z(TOP_SCREEN_HUD_Z)
    ));
}

#[inline(always)]
pub(super) fn cached_autosync_text(state: &impl GameplayScreenView, old_offset: f32, new_offset: f32) -> Arc<str> {
    let key = AutosyncTextKey {
        mode: state.autosync_mode() as u8,
        old_offset_bits: old_offset.to_bits(),
        new_offset_bits: new_offset.to_bits(),
        stddev_bits: state.autosync_standard_deviation().to_bits(),
        sample_count: state.autosync_sample_count().min(u16::MAX as usize) as u16,
    };
    cached_text(&AUTOSYNC_TEXT_CACHE, key, TEXT_CACHE_LIMIT, || {
        let collecting_sample = state
            .autosync_sample_count()
            .saturating_add(1)
            .min(AUTOSYNC_OFFSET_SAMPLE_COUNT);
        format!(
            "Old offset: {old_offset:0.3}\nNew offset: {new_offset:0.3}\nStandard deviation: {stddev:0.3}\nCollecting sample: {collecting_sample} / {max_samples}",
            stddev = state.autosync_standard_deviation(),
            max_samples = AUTOSYNC_OFFSET_SAMPLE_COUNT,
        )
    })
}

pub fn prewarm_text_layout(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
    state: &impl GameplayScreenView,
) {
    let policy = state.presentation().runtime_view.policy;
    prewarm_score_counter_layout(
        cache,
        fonts,
        machine_font_key(state.presentation().machine_font(), FontRole::Numbers),
    );
    if !state.presentation().rate_text.is_empty() {
        cache.prewarm_text(fonts, "miso", state.presentation().rate_text.as_ref(), None);
    }
    prewarm_life_text_slots(cache, scratch, fonts, state.num_players());
    prewarm_bpm_text_slot(cache, scratch, fonts);
    for player in 0..state.num_players() {
        let profile = &state.profiles()[player];
        if profile.show_golf_score && profile.golf_stroke_feedback {
            let side = runtime_profile_side(state, player);
            prewarm_prepared_inline_text_slot(
                cache,
                scratch,
                fonts,
                "miso",
                InlineText::copy_from("+0123456789").unwrap(),
                FRAME_TEXT_GOLF_BASE + u8::from(side == profile_data::PlayerSide::P2),
                TextAlign::Left,
                FRAME_TEXT_VERTEX_BUFFERS,
            );
            cache.prewarm_text_aligned(fonts, "miso", &tr("Golf", "Ace"), None, TextAlign::Left);
        }
    }
    deadsync_song_lua::playback::prewarm_text_layout(cache, fonts, &state.gameplay);
    for player in 0..state.num_players() {
        let chart = &state.charts()[player];
        let meter_text = cached_meter_text(chart.meter);
        cache.prewarm_text(
            fonts,
            machine_font_key(state.presentation().machine_font(), FontRole::Header),
            meter_text.as_ref(),
            None,
        );
        let detail = color::difficulty_display_name_for_song(
            &chart.difficulty,
            &state.song().title,
            policy.zmod_rating_box_text,
        );
        cache.prewarm_text(fonts, "miso", detail, None);
    }
    cache.prewarm_text(
        fonts,
        machine_font_key(state.presentation().machine_font(), FontRole::Header),
        state.presentation().stage_intro_text.as_ref(),
        None,
    );
    for label in ["Assist Tick", "Hit Tick", "AutoSync Song", "AutoSync Machine"] {
        cache.prewarm_text_aligned(fonts, "miso", label, None, TextAlign::Center);
    }
    for key in ["ContinueHoldingStartGiveUp", "ContinueHoldingBackGiveUp", "DontGoBack"] {
        cache.prewarm_text_aligned(fonts, "miso", &tr("Gameplay", key), None, TextAlign::Left);
    }
    cache.prewarm_text(fonts, "miso", &tr("Lobby", "DisconnectBasicPrompt"), None);
    if let Some(text) = state.presentation().replay_status_text.as_ref() {
        cache.prewarm_text(fonts, "miso", text.as_ref(), None);
    }
    if let Some(text) = sync_offset_overlay_message(state) {
        cache.prewarm_text(fonts, "miso", text.as_ref(), None);
    }
    if state.autosync_mode() != AutosyncMode::Off {
        let (old_offset, new_offset) = if state.autosync_mode() == AutosyncMode::Machine {
            (
                state.initial_global_offset_seconds(),
                state.global_offset_seconds(),
            )
        } else {
            (
                state.initial_song_offset_seconds(),
                state.song_offset_seconds(),
            )
        };
        let text = cached_autosync_text(state, old_offset, new_offset);
        cache.prewarm_text(fonts, "miso", text.as_ref(), None);
    }
    if !state.presentation().runtime_view.policy.smx_input
        || !state
            .profiles()
            .iter()
            .take(state.num_players())
            .any(|profile| profile.smx_fsr_display)
    {
        return;
    }
    let font_name = machine_font_key(state.presentation().machine_font(), FontRole::Normal);
    cache.prewarm_u16_domain(fonts, font_name, 0, 500, None, TextAlign::Left);
    scratch.prewarm_draw_sort(16);
}

/// Reserve the presentation buffers behind the bounded per-player notefield
/// actor envelope before the song starts. Song Lua can still exceed this base
/// envelope and is measured separately by its fixture class.
pub fn prewarm_compose_storage(scratch: &mut ComposeScratch, state: &impl GameplayScreenView) {
    deadsync_assets::gameplay_presentation::prewarm_compose_storage(scratch, state.num_players());
}

