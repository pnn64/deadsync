use crate::{Mat4, Vec3, Vec4};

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
