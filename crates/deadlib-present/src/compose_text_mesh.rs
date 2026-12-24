use super::super::{
    CachedGlyph, CachedLine, TextPageId, build_text_mesh_batches_for_align, glyph_mesh_page,
    limited_text_scale, scaled_translation, text_mesh_quad, visit_text_mesh_quads,
};
use super::{Matrix4, TextAlign, TexturedMeshVertex, Vector3};

const VALUES: [f32; 12] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.37,
    -812.5,
    1e-40,
    f32::MIN_POSITIVE,
    f32::MAX,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NAN,
];

/// Bits of a value, treating every NaN as the same one.
fn bits(value: f32) -> u32 {
    if value.is_nan() {
        f32::NAN.to_bits()
    } else {
        value.to_bits()
    }
}

#[test]
fn scaled_translation_matches_the_matrix_product() {
    for x in VALUES {
        for y in VALUES {
            for (z, sx) in VALUES.into_iter().zip(VALUES.into_iter().rev()) {
                for sy in VALUES {
                    let translation = Vector3::new(x, y, z);
                    let expected = Matrix4::from_translation(translation)
                        * Matrix4::from_scale(Vector3::new(sx, sy, 1.0));
                    let actual = scaled_translation(translation, sx, sy);
                    assert_eq!(
                        actual.to_cols_array().map(bits),
                        expected.to_cols_array().map(bits),
                        "translation {translation:?} scale {sx} {sy}"
                    );
                }
            }
        }
    }
}

/// The limit rules, with a separate case for every unset limit.
fn reference_axis(size: f32, scale: f32, fit_s: f32, max: Option<f32>, max_pre_zoom: bool) -> f32 {
    let before_zoom = size * fit_s;
    let extent = if max_pre_zoom {
        before_zoom
    } else {
        before_zoom * scale
    };
    let max_s = match max {
        Some(max) if extent > max => (max / extent).max(0.0),
        _ => 1.0,
    };
    scale * fit_s * max_s
}

#[test]
fn unset_text_limits_leave_the_scale_unchanged() {
    let limits = [
        None,
        Some(0.0),
        Some(40.0),
        Some(-3.0),
        Some(1e9),
        Some(f32::INFINITY),
    ];
    for size in [[120.0, 20.0], [0.0, 20.0], [120.0, 0.0], [2.0, -4.0]] {
        for scale in [[1.0, 1.0], [0.5, -2.0], [0.0, 3.0]] {
            for fit in limits.iter().flat_map(|&w| limits.map(|h| [w, h])) {
                let fit_axis = |limit: Option<f32>, size: f32| match limit {
                    None => f32::INFINITY,
                    Some(limit) if size > 0.0 => limit / size,
                    Some(_) => 1.0,
                };
                let [w, h] = [fit_axis(fit[0], size[0]), fit_axis(fit[1], size[1])];
                let fit_s = if w.is_infinite() && h.is_infinite() {
                    1.0
                } else {
                    w.min(h).max(0.0)
                };
                for max in limits.iter().flat_map(|&w| limits.map(|h| [w, h])) {
                    for pre_zoom in [[false, true], [true, false]] {
                        let expected: [f32; 2] = std::array::from_fn(|axis| {
                            reference_axis(
                                size[axis],
                                scale[axis],
                                fit_s,
                                max[axis],
                                pre_zoom[axis],
                            )
                        });
                        assert_eq!(
                            limited_text_scale(size, scale, fit, max, pre_zoom).map(bits),
                            expected.map(bits),
                            "size {size:?} scale {scale:?} fit {fit:?} max {max:?} {pre_zoom:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn text_mesh_batches_split_pages_in_first_use_order() {
    let page = TextPageId::from_index;
    // Fill pages 2, 0, 2, 1 and 0, with one glyph that draws nothing. Only the
    // first and last glyphs have a stroke.
    let glyphs: Vec<_> = [
        (2, true),
        (0, true),
        (2, false),
        (2, true),
        (1, true),
        (0, true),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (fill, draw_quad))| CachedGlyph {
        texture_page: page(fill),
        stroke_page: (index == 0 || index == 5).then(|| page(3)),
        uv_scale: [0.1, 0.2],
        uv_offset: [index as f32 * 0.1, 0.5],
        size: [8.0 + index as f32, 12.0],
        offset: [0.5, -9.0],
        advance_i32: 7 + index as i32,
        char_index: index,
        draw_quad,
    })
    .collect();
    let lines = [(24, 0, 3), (30, 3, 3)].map(|(width_i32, glyph_start, glyph_len)| CachedLine {
        width_i32,
        glyph_start,
        glyph_len,
    });
    for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
        for (stroke, pages) in [(false, vec![2, 0, 1]), (true, vec![3])] {
            let batches =
                build_text_mesh_batches_for_align(9, 14, 18, 30, &lines, &glyphs, align, stroke);
            assert_eq!(
                batches
                    .iter()
                    .map(|batch| batch.texture_page)
                    .collect::<Vec<_>>(),
                pages.into_iter().map(page).collect::<Vec<_>>()
            );
            for batch in &batches {
                let mut expected: Vec<TexturedMeshVertex> = Vec::new();
                visit_text_mesh_quads(
                    14,
                    18,
                    30,
                    &lines,
                    &glyphs,
                    align,
                    stroke,
                    |page, x, y, size, uv_scale, uv_offset| {
                        if page == batch.texture_page {
                            expected.extend(text_mesh_quad(x, y, size, uv_scale, uv_offset));
                        }
                    },
                );
                let quads = glyphs
                    .iter()
                    .filter(|glyph| glyph_mesh_page(glyph, stroke) == Some(batch.texture_page))
                    .count();
                assert_eq!(batch.vertices.len(), quads * 6);
                assert_eq!(batch.vertices[..], expected[..]);
            }
        }
    }
}
