use deadlib_present::actors::{Actor, TextAlign, TextContent};
use deadlib_present::compose::TextLayoutCache;
use deadlib_present::dsl::TextBuilder;
use deadlib_present::font;

const MAX_SCORE_GLYPHS: usize = 11;
const SCORE_GLYPH_TEXT: [&str; 11] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "."];
const LEADING_SCORE_ALPHA: f32 = 1.0;
const TRAILING_SCORE_ALPHA: f32 = 0.65;

#[inline(always)]
pub(crate) const fn score_comparison_enabled(
    player_count: usize,
    show_ex_score: [bool; 2],
) -> bool {
    player_count == 2 && show_ex_score[0] == show_ex_score[1]
}

/// Match Simply Love's two-player score emphasis: ties remain fully opaque,
/// while only the trailing player's score is dimmed.
#[inline(always)]
pub(crate) fn score_leader_alphas(scores: [f64; 2]) -> [f32; 2] {
    match scores[0].partial_cmp(&scores[1]) {
        Some(std::cmp::Ordering::Greater) => [LEADING_SCORE_ALPHA, TRAILING_SCORE_ALPHA],
        Some(std::cmp::Ordering::Less) => [TRAILING_SCORE_ALPHA, LEADING_SCORE_ALPHA],
        Some(std::cmp::Ordering::Equal) | None => [LEADING_SCORE_ALPHA; 2],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScoreGlyphs {
    bytes: [u8; MAX_SCORE_GLYPHS],
    len: u8,
}

impl ScoreGlyphs {
    fn from_centi(centi: u32) -> Self {
        let whole = centi / 100;
        let fraction = centi % 100;
        let whole_digits = if whole == 0 {
            1
        } else {
            whole.ilog10() as usize + 1
        };
        let mut bytes = [0; MAX_SCORE_GLYPHS];
        let mut remaining = whole;
        for index in (0..whole_digits).rev() {
            bytes[index] = b'0' + (remaining % 10) as u8;
            remaining /= 10;
        }
        bytes[whole_digits] = b'.';
        bytes[whole_digits + 1] = b'0' + (fraction / 10) as u8;
        bytes[whole_digits + 2] = b'0' + (fraction % 10) as u8;
        Self {
            bytes,
            len: (whole_digits + 3) as u8,
        }
    }

    #[inline(always)]
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    #[cfg(test)]
    fn as_str(&self) -> &str {
        // Every byte is written from an ASCII digit or punctuation literal.
        std::str::from_utf8(self.as_bytes()).expect("score glyphs must remain ASCII")
    }
}

#[derive(Clone, Copy)]
pub struct ScoreCounterParams {
    pub value: f64,
    pub font: &'static str,
    pub position: [f32; 2],
    pub align: [f32; 2],
    pub text_align: TextAlign,
    pub zoom: f32,
    pub color: [f32; 4],
    pub z: i16,
}

#[inline(always)]
fn quantize_centi(value: f64) -> u32 {
    let value = if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    };
    ((value * 100.0).round()).clamp(0.0, f64::from(u32::MAX)) as u32
}

#[inline(always)]
const fn score_glyph_text(byte: u8) -> &'static str {
    match byte {
        b'0'..=b'9' => SCORE_GLYPH_TEXT[(byte - b'0') as usize],
        b'.' => SCORE_GLYPH_TEXT[10],
        _ => "",
    }
}

/// Append a fixed-two-decimal score for callers without retained HUD state.
pub fn push_score_counter(
    actors: &mut Vec<Actor>,
    fonts: &font::FontMap,
    params: ScoreCounterParams,
) {
    ScoreCounterCache::default().push(actors, fonts, params);
}

#[derive(Default)]
pub(crate) struct ScoreCounterCache {
    layout: Option<ScoreLayout>,
}

struct ScoreLayout {
    font: &'static str,
    font_chain: u64,
    centi: u32,
    glyphs: [(&'static str, f32); MAX_SCORE_GLYPHS],
    len: usize,
    logical_width: i32,
}

impl ScoreLayout {
    fn new(font_name: &'static str, font: &font::Font, fonts: &font::FontMap, centi: u32) -> Self {
        let mut layout = Self {
            font: font_name,
            font_chain: font.chain_key,
            centi,
            glyphs: [("", 0.0); MAX_SCORE_GLYPHS],
            len: 0,
            logical_width: 0,
        };
        for &byte in ScoreGlyphs::from_centi(centi).as_bytes() {
            if let Some(glyph) = font::find_glyph(font, char::from(byte), fonts) {
                layout.logical_width = layout.logical_width.saturating_add(glyph.advance_i32);
                layout.glyphs[layout.len] = (score_glyph_text(byte), glyph.advance_i32 as f32);
                layout.len += 1;
            }
        }
        layout
    }
}

impl ScoreCounterCache {
    pub(crate) fn push(
        &mut self,
        actors: &mut Vec<Actor>,
        fonts: &font::FontMap,
        params: ScoreCounterParams,
    ) {
        let Some(metrics_font) = fonts.get(params.font) else {
            self.layout = None;
            return;
        };
        let centi = quantize_centi(params.value);
        // Loaded fonts carry a chain identity, including their fallback metrics.
        if metrics_font.chain_key == 0
            || self.layout.as_ref().is_none_or(|layout| {
                layout.centi != centi
                    || layout.font != params.font
                    || layout.font_chain != metrics_font.chain_key
            })
        {
            self.layout = Some(ScoreLayout::new(params.font, metrics_font, fonts, centi));
        }
        let layout = self.layout.as_ref().expect("score layout is available");
        push_score_glyphs(actors, params, layout);
    }
}

fn push_score_glyphs(actors: &mut Vec<Actor>, params: ScoreCounterParams, layout: &ScoreLayout) {
    let logical_width = layout.logical_width;
    let glyphs = &layout.glyphs[..layout.len];
    let block_width = logical_width.saturating_add(logical_width & 1);
    let width_padding = block_width.saturating_sub(logical_width);
    let line_padding = match params.text_align {
        TextAlign::Left => 0,
        TextAlign::Center => width_padding * ((block_width / 2) & 1),
        TextAlign::Right => width_padding,
    };
    let mut cursor_x = (line_padding as f32).mul_add(
        params.zoom,
        (params.align[0] * block_width as f32).mul_add(-params.zoom, params.position[0]),
    );

    actors.reserve(glyphs.len());
    for &(text, advance) in glyphs {
        let mut actor = TextBuilder::new();
        actor.font(params.font);
        actor.settext(TextContent::Static(text));
        actor.align(0.0, params.align[1]);
        actor.horizalign(TextAlign::Left);
        actor.xy(cursor_x, params.position[1]);
        actor.zoom(params.zoom);
        actor.diffuse(params.color);
        actor.z(params.z);
        actors.push(actor.build(0));
        cursor_x = advance.mul_add(params.zoom, cursor_x);
    }
}

pub fn prewarm_score_counter_layout(
    cache: &mut TextLayoutCache,
    fonts: &font::FontMap,
    font_name: &'static str,
) {
    for glyph in SCORE_GLYPH_TEXT {
        cache.prewarm_text_aligned(fonts, font_name, glyph, None, TextAlign::Left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_present::compose::build_screen;
    use deadlib_present::font::{Font, Glyph, GlyphMap};
    use deadlib_present::space::Metrics;
    use deadlib_render_core::DrawOp;
    use deadlib_math::Vec4;
    use std::collections::HashMap;
    use std::sync::Arc;

    #[test]
    fn score_glyphs_match_fixed_two_decimal_formatting() {
        for (value, expected) in [
            (-1.0, "0.00"),
            (f64::NAN, "0.00"),
            (0.0, "0.00"),
            (0.005, "0.01"),
            (81.91, "81.91"),
            (100.0, "100.00"),
            (f64::from(u32::MAX) / 100.0, "42949672.95"),
        ] {
            assert_eq!(
                ScoreGlyphs::from_centi(quantize_centi(value)).as_str(),
                expected
            );
        }
    }

    #[test]
    fn score_comparison_requires_two_players_using_the_same_system() {
        assert!(!score_comparison_enabled(1, [false, false]));
        assert!(score_comparison_enabled(2, [false, false]));
        assert!(score_comparison_enabled(2, [true, true]));
        assert!(!score_comparison_enabled(2, [false, true]));
        assert!(!score_comparison_enabled(2, [true, false]));
    }

    #[test]
    fn score_leader_is_full_opacity_and_trailing_score_is_dimmed() {
        assert_eq!(score_leader_alphas([90.0, 89.0]), [1.0, 0.65]);
        assert_eq!(score_leader_alphas([89.0, 90.0]), [0.65, 1.0]);
        assert_eq!(score_leader_alphas([90.0, 90.0]), [1.0, 1.0]);
        assert_eq!(score_leader_alphas([f64::NAN, 90.0]), [1.0, 1.0]);
    }

    #[test]
    fn segmented_score_matches_full_text_geometry_for_variable_width_font() {
        let fonts = test_fonts();
        for (align, text_align) in [
            ([0.0, 0.0], TextAlign::Left),
            ([0.5, 0.5], TextAlign::Center),
            ([1.0, 1.0], TextAlign::Right),
        ] {
            let params = ScoreCounterParams {
                value: 81.91,
                font: "numbers",
                position: [320.0, 240.0],
                align,
                text_align,
                zoom: 0.25,
                color: [0.5, 0.75, 1.0, 1.0],
                z: 90,
            };
            let mut segmented = Vec::new();
            push_score_counter(&mut segmented, &fonts, params);

            let mut full = TextBuilder::new();
            full.font(params.font);
            full.settext(TextContent::Static("81.91"));
            full.align(params.align[0], params.align[1]);
            full.horizalign(params.text_align);
            full.xy(params.position[0], params.position[1]);
            full.zoom(params.zoom);
            full.diffuse(params.color);
            full.z(params.z);

            let full_vertices = composed_vertices(&[full.build(0)], &fonts);
            let segmented_vertices = composed_vertices(&segmented, &fonts);
            assert_eq!(segmented_vertices.len(), full_vertices.len());
            for (actual, expected) in segmented_vertices.iter().zip(full_vertices) {
                for (actual, expected) in actual.iter().zip(expected) {
                    assert!((actual - expected).abs() <= 1e-5);
                }
            }
        }
    }

    #[test]
    fn retained_score_layout_follows_value_font_and_live_style() {
        let mut fonts = test_fonts();
        let mut cached = ScoreCounterCache::default();
        let mut actual = Vec::new();
        let mut expected = Vec::new();
        for (frame, (value, size)) in [(81.91, 0.25), (81.911, 0.5), (99.25, 0.5), (99.25, 0.75)]
            .into_iter()
            .enumerate()
        {
            if frame == 3 {
                let font = fonts.get_mut("numbers").unwrap();
                font.chain_key += 1;
                font.ascii_glyphs[b'9' as usize]
                    .as_mut()
                    .unwrap()
                    .advance_i32 += 3;
            }
            let params = ScoreCounterParams {
                value,
                font: "numbers",
                position: [300.0 + frame as f32 * 0.25, 240.0 + frame as f32],
                align: [1.0, 0.5],
                text_align: TextAlign::Right,
                zoom: size,
                color: [0.2, 0.5, 0.9, 1.0 - frame as f32 * 0.1],
                z: 90 + frame as i16,
            };
            actual.clear();
            expected.clear();
            cached.push(&mut actual, &fonts, params);
            push_score_counter(&mut expected, &fonts, params);
            assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
        }
        assert_eq!(cached.layout.as_ref().unwrap().font_chain, 2);
    }

    #[test]
    fn score_prewarm_has_eleven_layouts() {
        let fonts = test_fonts();
        let mut cache = TextLayoutCache::new(64);
        cache.begin_frame_stats(true);
        prewarm_score_counter_layout(&mut cache, &fonts, "numbers");
        assert_eq!(cache.frame_stats().owned_entries, 11);
    }

    fn composed_vertices(actors: &[Actor], fonts: &font::FontMap) -> Vec<[f32; 5]> {
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 480.0,
            bottom: 0.0,
        };
        let frame = build_screen(actors, [0.0, 0.0, 0.0, 1.0], &metrics, fonts, 0.0);
        let mut out = Vec::new();
        for op in &frame.ops {
            let DrawOp::TexturedMesh(run) = op else {
                continue;
            };
            let vertices = &frame.tmesh_geometries[run.geometry as usize].vertices;
            let end = run.instance_start + run.instance_count;
            for instance in &frame.tmesh_instances[run.instance_start as usize..end as usize] {
                out.extend(vertices.iter().map(|vertex| {
                    let point = instance.transform()
                        * Vec4::new(vertex.pos[0], vertex.pos[1], vertex.pos[2], 1.0);
                    [point.x, point.y, point.z, vertex.uv[0], vertex.uv[1]]
                }));
            }
        }
        out
    }

    fn test_fonts() -> font::FontMap {
        let texture: Arc<str> = Arc::from("score-counter-test");
        let mut glyph_map = GlyphMap::default();
        for (index, ch) in "0123456789.".chars().enumerate() {
            let advance = if matches!(ch, '1' | '.') { 15 } else { 37 };
            glyph_map.insert(
                ch,
                Glyph {
                    texture_key: Arc::clone(&texture),
                    stroke_texture_key: None,
                    tex_rect: [0.0, 0.0, 1.0, 1.0],
                    uv_scale: [0.05, 1.0],
                    uv_offset: [index as f32 * 0.05, 0.0],
                    size: [advance as f32, 48.0],
                    offset: [0.0, -42.0],
                    advance: advance as f32,
                    advance_i32: advance,
                },
            );
        }
        let ascii_glyphs = Box::new(std::array::from_fn(|index| {
            char::from_u32(index as u32).and_then(|ch| glyph_map.get(&ch).cloned())
        }));
        font::FontMap::from_iter([(
            "numbers",
            Font {
                glyph_map,
                ascii_glyphs,
                default_glyph: None,
                line_spacing: 48,
                height: 48,
                fallback_font_name: None,
                cache_tag: 1,
                chain_key: 1,
                default_stroke_color: [0.0; 4],
                stroke_texture_map: HashMap::new(),
                texture_hints_map: HashMap::new(),
            },
        )])
    }
}
