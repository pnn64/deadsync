//! Draws the same shapes eight pixels at a time and with the scalar loops.
use super::*;
use deadlib_image::Rgba;
use deadlib_render_core::DepthMode;

const MODES: [BlendMode; 5] = [
    BlendMode::Alpha,
    BlendMode::Add,
    BlendMode::Multiply,
    BlendMode::Subtract,
    BlendMode::NoEffect,
];
const SIZES: [[usize; 2]; 5] = [[180, 40], [97, 33], [64, 64], [9, 21], [5, 11]];
const ODD: [f32; 6] = [
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    1e9,
    -1e30,
    f32::MAX,
];

struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn below(&mut self, end: u32) -> u32 {
        (self.next() >> 8) % end
    }

    fn within(&mut self, start: f32, end: f32) -> f32 {
        (self.next() >> 8) as f32 / 16_777_216.0 * (end - start) + start
    }

    fn color(&mut self) -> [f32; 4] {
        std::array::from_fn(|_| match self.below(4) {
            0 => 0.0,
            1 => 1.0,
            _ => self.within(0.0, 1.2),
        })
    }

    /// Puts a number that no scene should have into some of the shapes.
    fn spoil(&mut self, value: &mut f32) {
        if self.below(8) == 0 {
            *value = ODD[self.below(ODD.len() as u32) as usize];
        }
    }

    fn sampler(&mut self) -> SamplerDesc {
        SamplerDesc {
            filter: [SamplerFilter::Linear, SamplerFilter::Nearest]
                [usize::from(self.below(4) == 0)],
            wrap: [SamplerWrap::Clamp, SamplerWrap::Repeat][self.below(2) as usize],
            mipmaps: false,
        }
    }

    /// Large even areas like those of shapes, or a different color in every texel.
    fn image(&mut self) -> RgbaImage {
        let (width, height) = match self.below(5) {
            0 => (1, 1),
            1 => (1 + self.below(9), 1 + self.below(9)),
            _ => (1 + self.below(150), 1 + self.below(60)),
        };
        let cell = [1, 2 + self.below(30)][usize::from(self.below(4) > 0)];
        let palette: [[u8; 4]; 4] = std::array::from_fn(|i| {
            let alpha = [0, 255, 0, self.next() as u8][i];
            [
                self.next() as u8,
                self.next() as u8,
                self.next() as u8,
                alpha,
            ]
        });
        let one_color = self.below(2) == 0;
        let opaque = self.below(3) == 0;
        let salt = self.next() | 1;
        RgbaImage::from_fn(width, height, |x, y| {
            let place = (x / cell + 5 * (y / cell)).wrapping_mul(salt) >> 9;
            let mut color = palette[place as usize % 4];
            if one_color {
                color[..3].copy_from_slice(&palette[1][..3]);
            } else if color[3] == 0 {
                // What a transparent texel hides must not matter.
                color[0] = (x * 7 + y) as u8;
            }
            if opaque {
                color[3] = 255;
            }
            Rgba(color)
        })
    }

    /// Corners in the order in which sprites have them, maybe turned.
    fn corners(&mut self, [width, height]: [usize; 2]) -> [[f32; 2]; 4] {
        let across = |random: &mut Self, size: usize| match random.below(6) {
            0 => [0.0, size as f32],
            1 => [-3.0 * size as f32, 5.0 * size as f32],
            2 => [
                random.within(0.0, size as f32),
                random.within(0.0, size as f32),
            ],
            _ => [
                random.within(-9.0, 9.0),
                size as f32 + random.within(-9.0, 9.0),
            ],
        };
        let (x, y) = (across(self, width), across(self, height));
        let corners = [[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]];
        if self.below(4) > 0 {
            return corners;
        }
        let (sin, cos) = self.within(0.0, 6.3).sin_cos();
        corners.map(|[x, y]| [x * cos - y * sin + 20.0, x * sin + y * cos])
    }

    fn uvs(&mut self) -> [[f32; 2]; 4] {
        let [u, v] = std::array::from_fn(|_| match self.below(3) {
            0 => [0.0, 1.0],
            1 => {
                let start = self.within(-2.0, 2.0);
                [start, start + self.within(-0.5, 2.0)]
            }
            _ => [self.within(0.0, 1.0), self.within(0.0, 1.0)],
        });
        [[u[0], v[0]], [u[1], v[0]], [u[1], v[1]], [u[0], v[1]]]
    }

    /// Runs of colors that differ in one channel or in all of them.
    fn pixels(&mut self, count: usize) -> Vec<u32> {
        let run = 1 + self.below(40) as usize;
        let color = self.next();
        let near = color ^ ((1 + self.below(255)) << (8 * self.below(4)));
        let colors = [color, near, self.next()];
        (0..count).map(|i| colors[i / run % 3]).collect()
    }
}

/// Hides the pixels from the wide loops.
fn scalar(pixels: &mut [u32]) -> impl FnMut(usize, [f32; 4], BlendMode) + '_ {
    let mut writer = byte_writer(pixels);
    move |index, color, mode| writer.write(index, color, mode)
}

#[test]
fn sprites_match_the_scalar_loops() {
    if !wide::available() {
        return;
    }
    let mut random = Random(0x2545_f491);
    let mut wide_cases = 0;
    for case in 0..800 {
        let [width, height] = SIZES[case % SIZES.len()];
        let image = random.image();
        let opaque = texture_is_opaque(&image);
        let (corners, uvs) = (random.corners([width, height]), random.uvs());
        let vertices: [ScreenVertex; 4] = std::array::from_fn(|i| ScreenVertex {
            x: corners[i][0],
            y: corners[i][1],
            u: uvs[i][0],
            v: uvs[i][1],
        });
        let inv_denom = sprite_inv_denom(&vertices);
        let (tint, sampler) = (random.color(), random.sampler());
        let (mask, blend) = (random.below(4) == 0, MODES[random.below(5) as usize]);
        let stripe = [random.below(height as u32) as usize, height];
        let mut expected = random.pixels(width * (stripe[1] - stripe[0]));
        let mut pixels = expected.clone();
        rasterize_prepared_sprite(
            &vertices,
            inv_denom,
            tint,
            mask,
            blend,
            (&image).into(),
            sampler,
            opaque,
            width,
            height,
            stripe[0],
            stripe[1],
            &mut scalar(&mut expected),
        );
        let drawn = wide::sprite(
            &mut pixels,
            [width, height],
            stripe,
            &vertices,
            inv_denom,
            tint,
            [mask, opaque],
            blend,
            (&image).into(),
            sampler,
        );
        if drawn {
            assert_eq!(pixels, expected, "case {case}");
            wide_cases += 1;
        }
    }
    assert!(wide_cases > 600, "only {wide_cases} cases were wide");
}

#[test]
fn mesh_quads_match_the_scalar_loops() {
    let mut random = Random(0x9e37_79b9);
    for case in 0..500 {
        let [width, height] = SIZES[case % SIZES.len()];
        let image = random.image();
        let opaque = texture_is_opaque(&image);
        let mut triangles = Vec::new();
        for _ in 0..3 {
            let (corners, uvs) = (random.corners([width, height]), random.uvs());
            let color = random.color();
            let even = random.below(2) == 0;
            let depths = [random.within(-0.2, 1.2), random.within(-0.2, 1.2)];
            let mut vertices: [ScreenVertexTexColor; 4] = std::array::from_fn(|i| {
                let [x, y] = corners[i];
                let [u, v] = uvs[i];
                let color = if even { color } else { random.color() };
                ScreenVertexTexColor {
                    inv_w: 1.0,
                    z: depths[i % 2],
                    x,
                    y,
                    u,
                    v,
                    color,
                }
            });
            let corner = random.below(4) as usize;
            random.spoil(&mut vertices[corner].color[case % 4]);
            random.spoil(&mut vertices[corner].u);
            // Glyphs start with a vertical edge, sprites with a horizontal one.
            let order = [[0, 1, 2, 0, 2, 3], [0, 3, 2, 0, 2, 1]][random.below(2) as usize];
            for corners in order.as_chunks::<3>().0 {
                let vertices = corners.map(|corner| vertices[corner]);
                let [x, y] = [vertices.map(|v| v.x), vertices.map(|v| v.y)];
                if let Some(setup) = triangle_setup(x, y, width, height) {
                    triangles.push(PreparedTriangle {
                        object: 0,
                        vertices,
                        setup,
                    });
                }
            }
        }
        let (mask, blend) = (random.below(4) == 0, MODES[random.below(5) as usize]);
        let sampler = random.sampler();
        let mode = DepthMode::ALL[random.below(DepthMode::ALL.len() as u32) as usize];
        let (tested, unorm16) = (random.below(2) == 0, random.below(4) == 0);
        let start = random.below(height as u32) as usize;
        let count = width * (height - start);
        let mut results = Vec::new();
        let before = random.pixels(count);
        for wide in [false, true] {
            let mut pixels = before.clone();
            let mut depth = vec![0.6; if tested { count } else { 0 }];
            let mut rows = DepthRows {
                pixels: &mut depth,
                unorm16,
                mode,
            };
            macro_rules! draw_to {
                ($buffer:expr) => {
                    rasterize_prepared_tmesh(
                        &triangles,
                        mask,
                        blend,
                        (&image).into(),
                        sampler,
                        opaque,
                        start,
                        height,
                        $buffer,
                        width,
                        &mut rows,
                    )
                };
            }
            if wide {
                draw_to!(&mut byte_writer(&mut pixels));
            } else {
                draw_to!(&mut scalar(&mut pixels));
            }
            let depth: Vec<_> = depth.into_iter().map(f32::to_bits).collect();
            results.push((pixels, depth));
        }
        assert!(
            results[0] == results[1],
            "case {case}: {blend:?} {mode:?} {tested}"
        );
    }
}

#[test]
fn colored_triangles_match_the_scalar_loops() {
    let mut random = Random(0x1234_5678);
    for case in 0..400 {
        let [width, height] = SIZES[case % SIZES.len()];
        let corners = random.corners([width, height]);
        let mut vertices = [corners[0], corners[1], corners[2]].map(|[x, y]| {
            let color = random.color();
            ScreenVertexColor { x, y, color }
        });
        let corner = random.below(3) as usize;
        random.spoil(&mut vertices[corner].color[case % 4]);
        let Some(setup) =
            triangle_setup(vertices.map(|v| v.x), vertices.map(|v| v.y), width, height)
        else {
            continue;
        };
        let blend = MODES[random.below(5) as usize];
        let triangles = [PreparedTriangle {
            object: 0,
            vertices,
            setup,
        }];
        let mut expected = random.pixels(width * height);
        let mut pixels = expected.clone();
        let mut buffer = scalar(&mut expected);
        rasterize_prepared_mesh(&triangles, blend, 0, height, &mut buffer, width);
        drop(buffer);
        let mut buffer = byte_writer(&mut pixels);
        rasterize_prepared_mesh(&triangles, blend, 0, height, &mut buffer, width);
        assert_eq!(pixels, expected, "case {case}");
    }
}

#[test]
fn unusual_numbers_are_left_to_the_scalar_loops() {
    let image = RgbaImage::from_fn(9, 5, |x, y| Rgba([x as u8 * 20, y as u8 * 40, 90, 200]));
    let sampler = SamplerDesc {
        filter: SamplerFilter::Linear,
        wrap: SamplerWrap::Repeat,
        mipmaps: false,
    };
    for (case, value) in (0..ODD.len() * 6).map(|i| (i, ODD[i / 6])) {
        let mut vertices = [[-4.0, 2.0], [61.0, 2.0], [61.0, 19.0], [-4.0, 19.0]].map(|[x, y]| {
            let (u, v) = (x / 57.0, y / 17.0);
            ScreenVertex { x, y, u, v }
        });
        let mut tint = [0.3, 0.9, 1.0, 0.7];
        match case % 6 {
            0 => vertices[1].u = value,
            1 => vertices[2].v = value,
            2 => vertices[0].x = value,
            3 => vertices[3].y = value,
            field => tint[field - 2] = value,
        }
        let inv_denom = sprite_inv_denom(&vertices);
        let mut expected = vec![0x8011_4477; 64 * 21];
        let mut pixels = expected.clone();
        macro_rules! draw_to {
            ($buffer:expr) => {
                rasterize_prepared_sprite(
                    &vertices,
                    inv_denom,
                    tint,
                    false,
                    BlendMode::Alpha,
                    (&image).into(),
                    sampler,
                    false,
                    64,
                    21,
                    0,
                    21,
                    $buffer,
                )
            };
        }
        draw_to!(&mut scalar(&mut expected));
        draw_to!(&mut byte_writer(&mut pixels));
        assert_eq!(pixels, expected, "case {case}");
    }
}
