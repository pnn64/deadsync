//! These records are uploaded directly by the renderer backends.
use deadlib_render_core::upload::{UploadBytes, as_bytes, bytes_equal, bytes_of};
use deadlib_render_core::{
    CullMode, MeshVertex, SpriteInstanceRaw, TexturedMeshInstanceRaw, TexturedMeshVertex,
};
use std::mem::{offset_of, size_of};

#[test]
fn gpu_upload_records_keep_their_layout() {
    assert_eq!(size_of::<MeshVertex>(), 24);
    assert_eq!(offset_of!(MeshVertex, pos), 0);
    assert_eq!(offset_of!(MeshVertex, color), 8);

    assert_eq!(size_of::<TexturedMeshVertex>(), 60);
    assert_eq!(offset_of!(TexturedMeshVertex, normal), 0);
    assert_eq!(offset_of!(TexturedMeshVertex, pos), 16);
    assert_eq!(offset_of!(TexturedMeshVertex, uv), 28);
    assert_eq!(offset_of!(TexturedMeshVertex, color), 36);
    assert_eq!(offset_of!(TexturedMeshVertex, tex_matrix_scale), 52);

    assert_eq!(size_of::<SpriteInstanceRaw>(), 100);
    assert_eq!(offset_of!(SpriteInstanceRaw, center), 0);
    assert_eq!(offset_of!(SpriteInstanceRaw, size), 16);
    assert_eq!(offset_of!(SpriteInstanceRaw, rot_sin_cos), 24);
    assert_eq!(offset_of!(SpriteInstanceRaw, tint), 32);
    assert_eq!(offset_of!(SpriteInstanceRaw, uv_scale), 48);
    assert_eq!(offset_of!(SpriteInstanceRaw, uv_offset), 56);
    assert_eq!(offset_of!(SpriteInstanceRaw, local_offset), 64);
    assert_eq!(offset_of!(SpriteInstanceRaw, local_offset_rot_sin_cos), 72);
    assert_eq!(offset_of!(SpriteInstanceRaw, edge_fade), 80);
    assert_eq!(offset_of!(SpriteInstanceRaw, texture_mask), 96);

    assert_eq!(size_of::<TexturedMeshInstanceRaw>(), 184);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, model_col0), 0);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, model_col1), 16);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, model_col2), 32);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, model_col3), 48);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, tint), 64);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, uv_scale), 80);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, uv_offset), 88);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, uv_tex_shift), 96);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, texture_mask), 104);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, cull_mode), 108);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, sphere_rows), 112);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, additive_uv), 160);
    assert_eq!(offset_of!(TexturedMeshInstanceRaw, additive_texture), 176);
}

#[test]
fn raw_records_remain_uploadable_and_cull_values_match_shaders() {
    fn upload<T: UploadBytes>() {}
    upload::<MeshVertex>();
    upload::<TexturedMeshVertex>();
    upload::<SpriteInstanceRaw>();
    upload::<TexturedMeshInstanceRaw>();
    assert_eq!(size_of::<CullMode>(), 1);
    assert_eq!(CullMode::default(), CullMode::None);
    assert_eq!(CullMode::None as u8, 0);
    assert_eq!(CullMode::Back as u8, 1);
    assert_eq!(CullMode::Front as u8, 2);
}

// The previous repr(C)/Pod records are deliberately independent of the
// production layout macro. They serve as the original byte-level oracle.
mod oracle {
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    pub struct MeshVertex {
        pub pos: [f32; 2],
        pub color: [f32; 4],
    }

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    pub struct TexturedMeshVertex {
        pub normal: [f32; 4],
        pub pos: [f32; 3],
        pub uv: [f32; 2],
        pub color: [f32; 4],
        pub tex_matrix_scale: [f32; 2],
    }

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    pub struct SpriteInstanceRaw {
        pub center: [f32; 4],
        pub size: [f32; 2],
        pub rot_sin_cos: [f32; 2],
        pub tint: [f32; 4],
        pub uv_scale: [f32; 2],
        pub uv_offset: [f32; 2],
        pub local_offset: [f32; 2],
        pub local_offset_rot_sin_cos: [f32; 2],
        pub edge_fade: [f32; 4],
        pub texture_mask: f32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    pub struct TexturedMeshInstanceRaw {
        pub model_col0: [f32; 4],
        pub model_col1: [f32; 4],
        pub model_col2: [f32; 4],
        pub model_col3: [f32; 4],
        pub tint: [f32; 4],
        pub uv_scale: [f32; 2],
        pub uv_offset: [f32; 2],
        pub uv_tex_shift: [f32; 2],
        pub texture_mask: f32,
        pub cull_mode: f32,
        pub sphere_rows: [[f32; 4]; 3],
        pub additive_uv: [f32; 4],
        pub additive_texture: u64,
    }
}

trait Sample {
    fn sample(seed: &mut u64) -> Self;
}

fn random(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    *seed
}

impl Sample for f32 {
    fn sample(seed: &mut u64) -> Self {
        f32::from_bits((random(seed) >> 32) as u32)
    }
}

impl Sample for u64 {
    fn sample(seed: &mut u64) -> Self {
        random(seed)
    }
}

impl<T: Sample, const N: usize> Sample for [T; N] {
    fn sample(seed: &mut u64) -> Self {
        std::array::from_fn(|_| T::sample(seed))
    }
}

#[test]
fn records_have_identical_bytes_to_bytemuck() {
    let mut seed = 912476;
    macro_rules! check {
        ($name:ident, $($field:ident),+) => {{
            let values: [$name; 32] = std::array::from_fn(|_| $name {
                $($field: Sample::sample(&mut seed)),+
            });
            let old: [oracle::$name; 32] = values.map(|v| oracle::$name {
                $($field: v.$field),+
            });
            assert_eq!(as_bytes(&values), bytemuck::cast_slice(&old));
            assert_eq!(bytes_of(&values[0]), bytemuck::bytes_of(&old[0]));
            assert_eq!(as_bytes(&values).as_ptr(), values.as_ptr().cast::<u8>());
            assert!(bytes_equal(&values[0], &values[0]));
            assert!(!bytes_equal(&values[0], &values[1]));
        }};
    }
    check!(MeshVertex, pos, color);
    check!(TexturedMeshVertex, normal, pos, uv, color, tex_matrix_scale);
    check!(
        SpriteInstanceRaw,
        center,
        size,
        rot_sin_cos,
        tint,
        uv_scale,
        uv_offset,
        local_offset,
        local_offset_rot_sin_cos,
        edge_fade,
        texture_mask
    );
    check!(
        TexturedMeshInstanceRaw,
        model_col0,
        model_col1,
        model_col2,
        model_col3,
        tint,
        uv_scale,
        uv_offset,
        uv_tex_shift,
        texture_mask,
        cull_mode,
        sphere_rows,
        additive_uv,
        additive_texture
    );
}

#[test]
fn views_and_equality_cover_empty_unaligned_and_tail_sizes() {
    fn check<const N: usize>() {
        let mut left = [0u8; N];
        let mut right = left;
        assert_eq!(bytes_of(&left), bytemuck::cast_slice::<u8, u8>(&left));
        assert!(bytes_equal(&left, &right));
        for i in 0..N {
            left[i] = 0xff;
            assert!(!bytes_equal(&left, &right), "size {N}, offset {i}");
            right[i] = 0xff;
            assert!(bytes_equal(&left, &right));
        }
        #[repr(align(16))]
        struct Aligned([u8; 258]);
        let mut a = Aligned([0; 258]);
        let mut b = Aligned([0; 258]);
        let a = a.0[1..1 + N].first_chunk_mut::<N>().unwrap();
        let b = b.0[1..1 + N].first_chunk_mut::<N>().unwrap();
        assert!(bytes_equal(a, b));
        if N > 0 {
            b[N - 1] = 1;
            assert!(!bytes_equal(a, b));
        }
    }

    check::<0>();
    check::<1>();
    check::<15>();
    check::<16>();
    check::<17>();
    check::<24>();
    check::<60>();
    check::<64>();
    check::<100>();
    check::<184>();
    check::<255>();
    check::<256>();
    check::<257>();
    assert_eq!(as_bytes(&[] as &[u64]), &[]);
    assert_eq!(as_bytes(&[[0u8; 0]; 5]), &[]);
}

#[test]
fn matrix_views_preserve_float_bits_and_contiguous_layout() {
    use deadlib_math::Mat4;
    let mut seed = 0x519a_917f;
    let arrays: [[f32; 16]; 32] = Sample::sample(&mut seed);
    let matrices = arrays.map(|a| Mat4::from_cols_array(&a));
    let view = Mat4::slice_as_cols_arrays(&matrices);
    assert_eq!(view.as_ptr().cast::<u8>(), matrices.as_ptr().cast::<u8>());
    assert_eq!(as_bytes(view), bytemuck::cast_slice(&arrays));
    assert!(Mat4::slice_as_cols_arrays(&[]).is_empty());
}
