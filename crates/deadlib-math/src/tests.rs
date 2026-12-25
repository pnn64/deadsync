use crate::{Fma, Mat4, Vec3, Vec4, Wrap};

#[test]
fn column_storage_matches_renderer_uploads() {
    let columns = core::array::from_fn(|i| f32::from_bits(0x3f80_0000 + i as u32));
    let matrix = Mat4::from_cols_array(&columns);
    assert_eq!(core::mem::size_of::<Mat4>(), 64);
    assert_eq!(core::mem::align_of::<Mat4>(), 16);
    assert_eq!(matrix.as_ref().map(f32::to_bits), columns.map(f32::to_bits));
    assert_eq!(
        matrix.row(1).to_array(),
        [columns[1], columns[5], columns[9], columns[13]]
    );
    assert_eq!(matrix.transpose().transpose().to_cols_array(), columns);
}

#[test]
fn quad_projection_preserves_the_single_point_divides() {
    let camera = Mat4::frustum_rh_gl(-0.75, 1.0, -0.5, 0.5, 1.0, 1000.0);
    let x = [-12.25, 2.0, 19.75, 7.0];
    let y = [2.0, 3.25, -5.0, -17.25];
    let z = -0.0025;
    let (screen_x, screen_y) = camera.project_quad_xy(x.into(), y.into(), z).unwrap();
    for i in 0..4 {
        let clip = camera * Vec4::new(x[i], y[i], z, 1.0);
        assert_eq!(screen_x[i].to_bits(), (clip.x / clip.w).to_bits());
        assert_eq!(screen_y[i].to_bits(), (clip.y / clip.w).to_bits());
    }
    assert!(camera.project_quad_xy(x.into(), y.into(), -0.0).is_none());
}

#[test]
fn precise_change_of_basis_preserves_perspective_depth() {
    let camera = Mat4::frustum_rh_gl(-1.0, 1.0, -0.7, 0.7, 1.0, 4000.0)
        * Mat4::from_translation(Vec3::new(0.0, 0.0, -3600.0));
    let model = Mat4::from_translation(Vec3::new(12.0, -18.0, 1.25));
    let projected = camera.conjugate_precise(model);
    let source = Vec4::new(50.0, -17.0, 1.0, 1.0);
    let expected = camera * (model * source);
    let actual = projected * (camera * source);
    // The final matrix and clip products are f32. Only the change of basis
    // is widened, which keeps the depth error well below a pixel here.
    assert!(
        (actual - expected).abs().max_element() < 0.003,
        "{actual:?} vs {expected:?}"
    );
}

#[test]
fn fma_rounds_once_like_the_runtime() {
    let same = |x: f32, a: f32, b: f32| {
        let (actual, expected) = (x.fma(a, b), x.mul_add(a, b));
        assert!(
            actual.to_bits() == expected.to_bits() || (actual.is_nan() && expected.is_nan()),
            "{x:e} * {a:e} + {b:e}: {actual:e}, expected {expected:e}"
        );
    };
    let tiny = f32::from_bits(1);
    // These products lie exactly between two f32 values and the addend moves
    // them off it by less than an f64 can hold, first down and then up. Rounding
    // the f64 sum would pick the even neighbor, which is the wrong one.
    let ulp = f32::EPSILON;
    same(1.0 + ulp, 1.5, -tiny);
    same(1.0 + 3.0 * ulp, 1.5, tiny);
    // The same products without an addend are true ties.
    same(1.0 + ulp, 1.5, 0.0);
    same(1.0 + 3.0 * ulp, 1.5, 0.0);
    // Subnormal results have the same trap at half the smallest step: this
    // product is just below it, so the sum must round down to the addend.
    let half = 2.0_f32.powi(-75);
    let addend = f32::from_bits(0x0040_0001);
    assert_eq!(
        (half * (1.0 + ulp))
            .fma(half * (1.0 - ulp), addend)
            .to_bits(),
        addend.to_bits()
    );

    let special = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.5,
        3.0,
        tiny,
        -tiny,
        1.0e-30,
        f32::EPSILON,
        f32::MIN_POSITIVE,
        f32::MAX,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for x in special {
        for a in special {
            for b in special {
                same(x, a, b);
            }
        }
    }

    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for case in 0..200_000 {
        let (wide, extra) = (next(), next());
        let (low, high) = (wide as u32, (wide >> 32) as u32);
        let bits = f32::from_bits;
        match case % 5 {
            // Any bit pattern.
            0 => same(bits(low), bits(high), bits(extra as u32)),
            // Fixed-point values, which often tie exactly.
            1 => same(
                f32::from(low as i16) / 256.0,
                f32::from(high as i16) / 1024.0,
                f32::from(extra as i16) / 64.0,
            ),
            // Short mantissas with an addend many exponents away.
            2 => {
                let (x, a) = (
                    bits(0x3f80_0000 | (low & 0x7ff) << 12),
                    bits(0x3f80_0000 | (high & 0x7ff) << 12),
                );
                same(x, a, x * a * ((extra % 60) as f32 - 30.0).exp2());
            }
            // Cancellation.
            3 => {
                let (x, a) = (bits(low), bits(high));
                let near = (x * a).to_bits().wrapping_add((extra % 5) as u32);
                same(x, a, -bits(near.wrapping_sub(2)));
            }
            // Results around and below the smallest normal value.
            _ => same(
                bits(low & 0x9fff_ffff),
                bits(high & 0x9fff_ffff | 0x2000_0000),
                bits(extra as u32 & 0x80ff_ffff),
            ),
        }
    }
}

#[test]
fn wrap_and_floored_match_the_runtime() {
    let same = |actual: f32, expected: f32, what: &str| {
        assert!(
            actual.to_bits() == expected.to_bits() || (actual.is_nan() && expected.is_nan()),
            "{what}: {actual:e}, expected {expected:e}"
        );
    };
    let check = |x: f32, period: f32| {
        same(
            x.remainder(period),
            x % period,
            &format!("{x:e} % {period:e}"),
        );
        same(
            x.wrap(period),
            x.rem_euclid(period),
            &format!("{x:e} wrapped to {period:e}"),
        );
        same(x.floored(), x.floor(), &format!("floor of {x:e}"));
        same(
            x.fraction(),
            x.rem_euclid(1.0),
            &format!("fraction of {x:e}"),
        );
    };
    let special = [
        0.0,
        1.0,
        0.5,
        3.0,
        360.0,
        f32::from_bits(1),
        1.0e-30,
        f32::EPSILON,
        f32::MIN_POSITIVE,
        // The last fraction and the first two values without one.
        8_388_607.5,
        8_388_608.0,
        8_388_609.0,
        // Around the largest quotient handled inline.
        268_435_440.0,
        268_435_456.0,
        f32::MAX,
        f32::INFINITY,
        f32::NAN,
    ];
    for x in special {
        for period in special {
            for signs in 0..4 {
                let flip = |value: f32, bit: i32| if signs & bit == 0 { value } else { -value };
                check(flip(x, 1), flip(period, 2));
            }
        }
    }

    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for case in 0..200_000 {
        let (low, high) = (next() as u32, next() as u32);
        let period = f32::from_bits(0x3580_0000 + high % 0x1400_0000);
        match case % 4 {
            // Any bit pattern.
            0 => check(f32::from_bits(low), f32::from_bits(high)),
            // Song beats and seconds with common periods.
            1 => check(
                (low as i32) as f32 / 1_048_576.0,
                [1.0, 4.0, 0.3, 360.0][high as usize % 4],
            ),
            // Exact multiples and their closest neighbors.
            2 => {
                let multiple = period * (low >> (high % 32)) as f32;
                let near = f32::from_bits(multiple.to_bits().wrapping_add(low % 3));
                check(near, period);
                check(-near, period);
            }
            // Quotients on both sides of the bound.
            _ => check(
                period * (268_435_456.0 * (0.9 + (low & 0xfff) as f32 / 20_000.0)),
                -period,
            ),
        }
    }
}
