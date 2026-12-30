//! Theme palette selection and shared color types.

pub use deadsync_core::color::{
    DifficultyColorScheme, JudgmentColorRole, JudgmentPalette, JudgmentPalettePreset,
};

/// The built-in palette used to resolve and edit judgment colors for this theme.
pub trait ThemeJudgmentPalette: crate::Theme {
    const JUDGMENT_PRESET: JudgmentPalettePreset;
}

/// Theme-owned judgment, accent, pad underglow, and difficulty display colors.
pub trait ThemePalette: ThemeJudgmentPalette {
    const JUDGMENT_RGBA: [[f32; 4]; 6];

    fn accent_rgba(active_color_index: i32) -> [f32; 4];

    fn underglow_rgba(active_color_index: i32, lone_pad: bool) -> [[f32; 4]; 2];

    fn difficulty_rgba(
        difficulty_name: &str,
        active_color_index: i32,
        scheme: DifficultyColorScheme,
    ) -> [f32; 4];
}
