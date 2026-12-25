mod animation;

use animation::PreparedNoteAnimations;
pub use animation::{NotePartAnimation, NotePartPhase};
use deadlib_math::{Fma, Wrap};

pub const NUM_QUANTIZATIONS: usize = 9;
pub const ITG_DANCE_COL_SPACING: i32 = 64;
pub const ITG_PUMP_COL_SPACING: i32 = 48;

#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub num_cols: usize,
    pub num_players: usize,
}

impl Style {
    #[inline(always)]
    #[must_use]
    pub const fn is_pump(self) -> bool {
        matches!(self.num_cols, 5 | 10)
    }

    #[inline(always)]
    #[must_use]
    pub const fn game_name(self) -> &'static str {
        if self.is_pump() { "pump" } else { "dance" }
    }

    #[inline(always)]
    #[must_use]
    pub const fn steps_type(self) -> &'static str {
        match self.num_cols {
            5 => "StepsType_Pump_Single",
            10 => "StepsType_Pump_Double",
            8 => "StepsType_Dance_Double",
            _ => "StepsType_Dance_Single",
        }
    }
}

#[must_use]
pub fn itg_column_xs(num_cols: usize) -> Vec<i32> {
    if num_cols == 0 {
        return Vec::new();
    }
    let spacing = if matches!(num_cols, 5 | 10) {
        ITG_PUMP_COL_SPACING
    } else {
        ITG_DANCE_COL_SPACING
    };
    let half_spacing = spacing / 2;
    (0..num_cols)
        .map(|i| {
            let centered = (i as i32 * spacing) - ((num_cols - 1) as i32 * half_spacing);
            if num_cols == 10 {
                centered + if i < 5 { -4 } else { 4 }
            } else {
                centered
            }
        })
        .collect()
}

bincode::wire_unit_enum! {
    list;
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    #[repr(usize)]
    pub enum Quantization {
        Q4th = 0,
        Q8th = 1,
        Q12th = 2,
        Q16th = 3,
        Q24th = 4,
        Q32nd = 5,
        Q48th = 6,
        Q64th = 7,
        Q192nd = 8,
    }
}

impl Quantization {
    pub const ALL: [Self; NUM_QUANTIZATIONS] = [
        Self::Q4th,
        Self::Q8th,
        Self::Q12th,
        Self::Q16th,
        Self::Q24th,
        Self::Q32nd,
        Self::Q48th,
        Self::Q64th,
        Self::Q192nd,
    ];

    pub const fn color_name(self) -> &'static str {
        [
            "4th", "8th", "12th", "16th", "24th", "32nd", "48th", "64th", "192nd",
        ][self as usize]
    }
}

pub const NOTE_ANIM_PART_COUNT: usize = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum NoteAnimPart {
    Tap = 0,
    Mine,
    Lift,
    Fake,
    HoldHead,
    HoldTopCap,
    HoldBody,
    HoldBottomCap,
    HoldTail,
    RollHead,
    RollTopCap,
    RollBody,
    RollBottomCap,
    RollTail,
}

impl NoteAnimPart {
    pub const ALL: [Self; NOTE_ANIM_PART_COUNT] = [
        Self::Tap,
        Self::Mine,
        Self::Lift,
        Self::Fake,
        Self::HoldHead,
        Self::HoldTopCap,
        Self::HoldBody,
        Self::HoldBottomCap,
        Self::HoldTail,
        Self::RollHead,
        Self::RollTopCap,
        Self::RollBody,
        Self::RollBottomCap,
        Self::RollTail,
    ];

    /// ITGmania shares hold metrics with rolls, despite their separate assets.
    #[must_use]
    pub const fn metric_prefix(self) -> &'static str {
        match self {
            Self::Tap => "TapNote",
            Self::Mine => "TapMine",
            Self::Lift => "TapLift",
            Self::Fake => "TapFake",
            Self::HoldHead | Self::RollHead => "HoldHead",
            Self::HoldTopCap | Self::RollTopCap => "HoldTopCap",
            Self::HoldBody | Self::RollBody => "HoldBody",
            Self::HoldBottomCap | Self::RollBottomCap => "HoldBottomCap",
            Self::HoldTail | Self::RollTail => "HoldTail",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NoteDisplayMetrics {
    pub draw_hold_head_for_taps_on_same_row: bool,
    pub draw_roll_head_for_taps_on_same_row: bool,
    pub tap_hold_roll_on_row_means_hold: bool,
    pub hold_head_is_above_wavy_parts: bool,
    pub hold_tail_is_above_wavy_parts: bool,
    pub start_drawing_hold_body_offset_from_head: f32,
    pub stop_drawing_hold_body_offset_from_tail: f32,
    pub hold_let_go_gray_percent: f32,
    pub flip_head_and_tail_when_reverse: bool,
    pub flip_hold_body_when_reverse: bool,
    pub top_hold_anchor_when_reverse: bool,
    pub hold_active_is_add_layer: bool,
    part_animations: PreparedNoteAnimations,
    part_texture_translate: [PreparedTextureTranslate; NOTE_ANIM_PART_COUNT],
}

impl NoteDisplayMetrics {
    #[must_use]
    pub fn part_animation(&self, part: NoteAnimPart) -> NotePartAnimation {
        self.part_animations.part(part)
    }

    pub fn set_part_animation(&mut self, part: NoteAnimPart, animation: NotePartAnimation) {
        self.update_part_animations(|current, settings| {
            if current == part { animation } else { settings }
        });
    }

    pub(crate) fn update_part_animations(
        &mut self,
        mut update: impl FnMut(NoteAnimPart, NotePartAnimation) -> NotePartAnimation,
    ) {
        self.part_animations = PreparedNoteAnimations::new(
            NoteAnimPart::ALL.map(|part| update(part, self.part_animation(part))),
        );
    }

    #[must_use]
    pub fn sample_animation_phases(
        &self,
        seconds: f32,
        beat: f32,
    ) -> [NotePartPhase; NOTE_ANIM_PART_COUNT] {
        self.part_animations.sample(seconds, beat)
    }

    #[must_use]
    pub fn sample_part_animation_phase(
        &self,
        part: NoteAnimPart,
        seconds: f32,
        beat: f32,
    ) -> NotePartPhase {
        self.part_animations.sample_part(part, seconds, beat)
    }

    #[must_use]
    pub const fn part_texture_translate(&self, part: NoteAnimPart) -> NotePartTextureTranslate {
        self.part_texture_translate[part as usize].metrics
    }

    pub fn set_part_texture_translate(&mut self, part: NoteAnimPart, metrics: NotePartTextureTranslate) {
        self.part_texture_translate[part as usize] = PreparedTextureTranslate::new(metrics);
    }

    pub(crate) fn copy_part_texture_translate(&mut self, part: NoteAnimPart, source: &Self) {
        self.part_texture_translate[part as usize] = source.part_texture_translate[part as usize];
    }

    pub(crate) fn share_hold_texture_translate_with_rolls(&mut self) {
        self.part_texture_translate.copy_within(
            NoteAnimPart::HoldHead as usize..NoteAnimPart::RollHead as usize,
            NoteAnimPart::RollHead as usize,
        );
    }

    #[inline(always)]
    #[must_use]
    pub fn part_uv_translation_for_quantization(
        &self,
        part: NoteAnimPart,
        note_beat: f32,
        quantization_idx: u8,
        is_addition: bool,
    ) -> [f32; 2] {
        let prepared = &self.part_texture_translate[part as usize];
        if !is_addition
            && prepared.metrics.note_color_type == NoteColorType::Denominator
            && let Some(&offset) = prepared.quantization_offsets.get(usize::from(quantization_idx))
        {
            return offset;
        }
        prepared.metrics.uv_translation(note_beat, quantization_idx, is_addition)
    }
}

#[must_use]
pub const fn clamped_hold_let_go_gray_percent(metrics: &NoteDisplayMetrics) -> f32 {
    metrics.hold_let_go_gray_percent.clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteColorType {
    Denominator,
    Progress,
    ProgressAlternate,
}

impl NoteColorType {
    #[must_use]
    pub fn from_metric(value: &str) -> Option<Self> {
        let value = value.trim().trim_matches('"').trim_matches('\'');
        if value.eq_ignore_ascii_case("Denominator") {
            Some(Self::Denominator)
        } else if value.eq_ignore_ascii_case("Progress") {
            Some(Self::Progress)
        } else if value.eq_ignore_ascii_case("ProgressAlternate") {
            Some(Self::ProgressAlternate)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NotePartTextureTranslate {
    pub addition_offset: [f32; 2],
    pub note_color_spacing: [f32; 2],
    pub note_color_count: i32,
    pub note_color_type: NoteColorType,
}

impl NotePartTextureTranslate {
    #[inline]
    fn uv_translation(self, note_beat: f32, quantization_idx: u8, is_addition: bool) -> [f32; 2] {
        let count = self.note_color_count.max(1);
        let countf = count as f32;
        let color = match self.note_color_type {
            NoteColorType::Denominator => i32::from(quantization_idx).min(count - 1) as f32,
            NoteColorType::Progress => integral_color_remainder(ceil(note_beat * countf), count),
            NoteColorType::ProgressAlternate => {
                let mut scaled = note_beat * countf;
                let in_fast_integer_range =
                    scaled.is_finite() && scaled.abs() < 9_223_372_036_854_775_808.0;
                let is_integer = if in_fast_integer_range {
                    scaled == scaled.floored()
                } else {
                    scaled - (scaled as i64 as f32) == 0.0
                };
                if is_integer {
                    scaled += countf - 1.0;
                }
                integral_color_remainder(ceil(scaled), count)
            }
        };
        let add = if is_addition {
            self.addition_offset
        } else {
            [0.0; 2]
        };
        [
            self.note_color_spacing[0].fma(color, add[0]),
            self.note_color_spacing[1].fma(color, add[1]),
        ]
    }
}

#[inline(always)]
fn ceil(value: f32) -> f32 {
    -(-value).floored()
}

#[inline(always)]
fn integral_color_remainder(value: f32, count: i32) -> f32 {
    if value == 0.0 {
        return value;
    }
    // Above 2^24, the floating-point divisor may intentionally round.
    if count <= 16_777_216 && value >= i32::MIN as f32 && value < 2_147_483_648.0 {
        let remainder = (value as i32) % count;
        if remainder == 0 && value.is_sign_negative() {
            -0.0
        } else {
            remainder as f32
        }
    } else {
        value % count as f32
    }
}

#[derive(Debug, Clone, Copy)]
struct PreparedTextureTranslate {
    metrics: NotePartTextureTranslate,
    quantization_offsets: [[f32; 2]; NUM_QUANTIZATIONS],
}

impl PreparedTextureTranslate {
    fn new(metrics: NotePartTextureTranslate) -> Self {
        let quantization_offsets = if metrics.note_color_type == NoteColorType::Denominator {
            std::array::from_fn(|quant| metrics.uv_translation(0.0, quant as u8, false))
        } else {
            [[0.0; 2]; NUM_QUANTIZATIONS]
        };
        Self {
            metrics,
            quantization_offsets,
        }
    }
}

impl Default for NotePartTextureTranslate {
    fn default() -> Self {
        Self {
            addition_offset: [0.0, 0.0],
            note_color_spacing: [0.0, 0.0],
            note_color_count: 8,
            note_color_type: NoteColorType::Denominator,
        }
    }
}

impl Default for NoteDisplayMetrics {
    fn default() -> Self {
        Self {
            draw_hold_head_for_taps_on_same_row: true,
            draw_roll_head_for_taps_on_same_row: true,
            tap_hold_roll_on_row_means_hold: true,
            hold_head_is_above_wavy_parts: true,
            hold_tail_is_above_wavy_parts: true,
            start_drawing_hold_body_offset_from_head: 0.0,
            stop_drawing_hold_body_offset_from_tail: 0.0,
            hold_let_go_gray_percent: 0.25,
            flip_head_and_tail_when_reverse: false,
            flip_hold_body_when_reverse: false,
            top_hold_anchor_when_reverse: false,
            hold_active_is_add_layer: false,
            part_animations: PreparedNoteAnimations::default(),
            part_texture_translate: [
                PreparedTextureTranslate::new(NotePartTextureTranslate::default());
                NOTE_ANIM_PART_COUNT
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_texture_offsets_preserve_all_color_modes() {
        let part = NoteAnimPart::Tap;
        let mut display = NoteDisplayMetrics::default();
        let mut metrics = NotePartTextureTranslate {
            addition_offset: [0.125, -0.25],
            note_color_spacing: [0.25, 0.5],
            note_color_count: 4,
            note_color_type: NoteColorType::Denominator,
        };
        display.set_part_texture_translate(part, metrics);
        for quant in 0..NUM_QUANTIZATIONS as u8 {
            let color = quant.min(3) as f32;
            assert_eq!(
                display.part_uv_translation_for_quantization(part, 0.0, quant, false),
                [0.25 * color, 0.5 * color],
            );
        }
        assert_eq!(
            display.part_uv_translation_for_quantization(part, 0.0, 2, true),
            [0.625, 0.75],
        );
        assert_eq!(
            display.part_uv_translation_for_quantization(part, 0.0, u8::MAX, false),
            [0.75, 1.5],
        );

        metrics.note_color_type = NoteColorType::Progress;
        display.set_part_texture_translate(part, metrics);
        assert_eq!(
            display.part_uv_translation_for_quantization(part, 0.3, 0, false),
            [0.5, 1.0],
        );
        assert_eq!(
            display.part_uv_translation_for_quantization(part, -0.25, 0, false),
            [-0.25, -0.5],
        );

        metrics.note_color_type = NoteColorType::ProgressAlternate;
        display.set_part_texture_translate(part, metrics);
        assert_eq!(
            display.part_uv_translation_for_quantization(part, 0.5, 0, false),
            [0.25, 0.5],
        );
        assert_eq!(
            display.part_uv_translation_for_quantization(part, 0.25, 0, false),
            [0.0, 0.0],
        );
    }

    #[test]
    fn itg_column_xs_center_columns_on_64px_spacing() {
        assert_eq!(itg_column_xs(0), Vec::<i32>::new());
        assert_eq!(itg_column_xs(4), vec![-96, -32, 32, 96]);
        assert_eq!(
            itg_column_xs(8),
            vec![-224, -160, -96, -32, 32, 96, 160, 224]
        );
    }

    #[test]
    fn itg_column_xs_uses_pump_spacing_and_double_gap() {
        assert_eq!(itg_column_xs(5), vec![-96, -48, 0, 48, 96]);
        assert_eq!(
            itg_column_xs(10),
            vec![-220, -172, -124, -76, -28, 28, 76, 124, 172, 220]
        );
    }

    #[test]
    fn clamped_hold_let_go_gray_percent_stays_in_unit_range() {
        let mut metrics = NoteDisplayMetrics {
            hold_let_go_gray_percent: -0.5,
            ..NoteDisplayMetrics::default()
        };
        assert_eq!(clamped_hold_let_go_gray_percent(&metrics), 0.0);

        metrics.hold_let_go_gray_percent = 0.33;
        assert_eq!(clamped_hold_let_go_gray_percent(&metrics), 0.33);

        metrics.hold_let_go_gray_percent = 1.5;
        assert_eq!(clamped_hold_let_go_gray_percent(&metrics), 1.0);
    }
}
